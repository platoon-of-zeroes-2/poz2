//! One player on several computers (issue #177): the right half of Options, Profile.
//!
//! A player is a key in `player_identity.key` ([`poz2_net::PlayerIdentity`]). Two ways lead to the
//! same player on another computer:
//!
//! - **Steam.** *Link Steam Account* on the other computer adds that one's own key to the account.
//!   The matchmaker then says which account this computer is of ([`DirectoryMsg::Account`]), and
//!   the community site does too; [`LobbyState::player_key`] remembers it, because the tag and the
//!   rows on a ladder go by the account's key.
//! - **A device code.** This computer encrypts its key, name, loadouts and map vetoes under a code
//!   ([`poz2_net::device_pairing`]) and leaves that with the matchmaker for a few minutes. The
//!   other one fetches it with the code and is the same player from then on. Its own key stays
//!   beside the new one as a backup.
//!
//! Either side is one [`Step`] at a time. Deriving keys from a code takes a good part of a second,
//! so threads do it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use poz2_net::device_pairing::{DEVICE_CODE_LEN, DEVICE_PAIRING_FEATURE, DeviceCodeKeys, MAX_BUNDLE_SETTINGS_BYTES};
use poz2_net::{
    DEVICE_CODE_TTL, DeviceBundle, DeviceCode, DevicePairingRefusal, DeviceView, DirectoryMsg, SealedBundle, TeamSize,
};
use serde::{Deserialize, Serialize};

use super::friends_ui::press;
use super::online::{BAD, GOOD, OnlineState, Pending, keep_matchmaker, send_mm};
use super::player_auth::{AuthState, PlayerAuth};
use super::profile_setup::{community_origin, is_default_name};
use super::widgets::{button, row, set_color, set_text, text};
use super::window::column;
use super::{
    BRASS, BRASS_DIM, BUTTON_TEXT, FIELD_BG, LoadoutProfile, LobbyState, MUTED, NetMode, OptionsTab, PAPER, ROW_BG,
    TextEditTarget, button_hover_style, clean_name, persist_profiles, sanitize_display_name, set_display,
};
use crate::gui::OptionsModalState;
use crate::ui_button::Interaction;
use crate::ui_theme::{Face, ThemedButton, hairline};

/// How long a server may take to answer, and to be connected to.
const ANSWER_WITHIN: Duration = Duration::from_secs(12);
/// Computers in the list; the last line counts the rest.
const LINES: usize = 4;
/// How long the copy button says what became of the click.
const TOLD_FOR: Duration = Duration::from_secs(2);
/// The place on the community site's page where computers are removed.
const MANAGE_PAGE: &str = "/link#manage-title";

/// The account this computer's key was added to, as `profiles.json` has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedAccount {
    /// The key of this computer it holds for.
    pub device_key: String,
    /// The key the account goes by.
    pub account_key: String,
    /// The player goes by the account's name here.
    #[serde(default)]
    pub name_taken: bool,
}

/// What goes along with a player's key. Everything in it may be missing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Carried {
    /// The name is the Steam account's, not one the player typed.
    name_from_steam: bool,
    active_profile: String,
    loadouts: Vec<LoadoutProfile>,
    /// By [`TeamSize::label`].
    vetoes: BTreeMap<String, Vec<String>>,
}

/// Which half of the page something is about: this computer's code, or another one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Give,
    Take,
}

/// How far the one thing under way is.
#[derive(Default)]
enum Step {
    #[default]
    Idle,
    /// Making a code and encrypting the key under it.
    Sealing(Pending<Result<(DeviceCode, SealedBundle), String>>),
    /// Waiting for the server to know this player.
    Sealed(DeviceCode, SealedBundle, Instant),
    /// The server was given it.
    Offered { code: DeviceCode, lookup_hex: String, since: Instant },
    /// The player reads the code off the screen.
    Shown { code: DeviceCode, lookup_hex: String, until: Instant },
    /// Deriving the keys from the code the player entered.
    Deriving(Pending<Result<DeviceCodeKeys, String>>),
    /// Waiting for a connection.
    Derived(DeviceCodeKeys, Instant),
    /// The server was asked.
    Asked(DeviceCodeKeys, Instant),
}

/// Part of [`OnlineState`].
#[derive(Default)]
pub(crate) struct Devices {
    /// The server on this connection passes device codes on, and has said anything at all. It
    /// names what it can do before all else.
    can_pair: bool,
    heard: bool,
    /// The computers of this player's account, as the server last said; none for a player with one.
    linked: Option<Vec<DeviceView>>,
    step: Step,
    note: Option<(Side, String, bool)>,
    /// The folder of `player_identity.key`; `None` for the usual one.
    pub(super) key_dir: Option<PathBuf>,
}

/// Whether a code can be handed to the server, or asked for there.
enum Ready {
    Yes,
    NotYet,
    Never(String),
}

impl Devices {
    fn say(&mut self, side: Side, line: impl Into<String>, good: bool) {
        self.note = Some((side, line.into(), good));
    }

    /// The step failed, or is done.
    fn end(&mut self, side: Side, line: impl Into<String>, good: bool) {
        self.step = Step::Idle;
        self.say(side, line, good);
    }

    /// Which half is at work.
    fn busy(&self) -> Option<Side> {
        match self.step {
            Step::Idle => None,
            Step::Sealing(_) | Step::Sealed(..) | Step::Offered { .. } | Step::Shown { .. } => Some(Side::Give),
            Step::Deriving(_) | Step::Derived(..) | Step::Asked(..) => Some(Side::Take),
        }
    }

    fn shown_code(&self) -> Option<&DeviceCode> {
        if let Step::Shown { code, .. } = &self.step { Some(code) } else { None }
    }

    /// The connection is gone. A code on the screen stays good.
    pub(super) fn hung_up(&mut self) {
        (self.can_pair, self.heard, self.linked) = (false, false, None);
    }
}

/// The folder the player's key is in. Unit tests name one, or have none.
fn key_dir(online: &OnlineState) -> Option<PathBuf> {
    online.devices.key_dir.clone().or_else(|| if cfg!(test) { None } else { poz2_vfs::poz2_data_dir() })
}

/// Run `work` on a thread of its own.
fn off_the_frame<T: Send + 'static>(work: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Pending<Result<T, String>> {
    let (tx, rx) = mpsc::channel();
    // Without a thread the sender is dropped, which reads as a failure.
    let _ = std::thread::Builder::new().name("poz2-device-code".into()).spawn(move || {
        let _ = tx.send(work().map_err(|err| format!("{err:#}")));
    });
    Pending::new(rx)
}

impl LobbyState {
    /// The key this player goes by: that of their account, if this computer was added to one. A
    /// server takes it for the key of this computer.
    pub fn player_key(&self) -> Option<String> {
        let own = self.pubkey_hex()?;
        let shared = self.profiles.account.as_ref().filter(|account| account.device_key == own);
        Some(shared.map_or(own, |account| account.account_key.clone()))
    }

    /// A server or the site said which account this computer is of: its own, or another.
    pub(super) fn learn_account(&mut self, account_key: &str) {
        let Some(own) = self.pubkey_hex() else { return };
        // Nothing else has a tag.
        if poz2_net::player_id_from_pubkey(account_key).is_none() || self.player_key().as_deref() == Some(account_key) {
            return;
        }
        self.profiles.account = (own != account_key)
            .then(|| SharedAccount { device_key: own, account_key: account_key.to_string(), name_taken: false });
        persist_profiles(self);
    }

    /// The computer joined an account: its player has that one's name from now on, whatever this
    /// one was called. `true` once; a name typed afterwards stays.
    pub(super) fn take_account_name(&mut self, name: &str) -> bool {
        let own = self.pubkey_hex();
        let Some(account) = &mut self.profiles.account else { return false };
        if account.name_taken || own.as_ref() != Some(&account.device_key) || !self.open {
            return false;
        }
        account.name_taken = true;
        self.become_known_as(name, true);
        true
    }

    /// The player at this computer is somebody who has a name already.
    fn become_known_as(&mut self, name: &str, from_steam: bool) {
        let name = clean_name(&sanitize_display_name(name));
        if !is_default_name(&name) {
            if self.typing_name() {
                super::escape_stack::cancel_text_edit(self);
            }
            self.wear_name(&name);
            let (typed, steam) = if from_steam { (None, Some(name)) } else { (Some(name), None) };
            (self.profiles.player_name, self.profiles.steam_name) = (typed, steam);
            self.profiles.profile_setup_dismissed = true;
            self.rebase_profile();
        }
        persist_profiles(self);
    }

    pub(super) fn typing_device_code(&self) -> bool {
        self.text_edit == Some(TextEditTarget::DeviceCode)
    }

    fn type_device_code(&mut self) {
        self.text_buffer.clear();
        self.text_edit = Some(TextEditTarget::DeviceCode);
        // The keys go to one field at a time.
        self.editing_join_addr = false;
        self.ranked.editing_server_addr = false;
    }
}

/// Append what may be part of a code to the field, in capitals and without dashes.
pub(super) fn push_code_text(buffer: &mut String, typed: &str) {
    let room = DEVICE_CODE_LEN.saturating_sub(buffer.chars().count());
    buffer.extend(typed.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).take(room));
}

/// `ABCD-EF` of `abcdef`.
fn in_groups(code: &str) -> String {
    let letters: Vec<char> = code.chars().collect();
    letters.chunks(4).map(|group| group.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

impl Carried {
    fn of(online: &OnlineState, lobby: &LobbyState) -> Self {
        let vetoes = TeamSize::AUTOMATCH.into_iter().map(|mode| (mode.label().to_string(), online.vetoes_of(mode).to_vec()));
        Self {
            name_from_steam: !lobby.has_own_name(),
            active_profile: lobby.profiles.active_profile.clone(),
            loadouts: lobby.profiles.profiles.clone(),
            vetoes: vetoes.filter(|(_, maps)| !maps.is_empty()).collect(),
        }
    }

    /// As much of it as a server takes.
    fn written(mut self) -> serde_json::Value {
        let fits = |carried: &Self| serde_json::to_vec(carried).is_ok_and(|text| text.len() <= MAX_BUNDLE_SETTINGS_BYTES);
        if !fits(&self) {
            self.loadouts.retain(|profile| profile.name == self.active_profile);
        }
        if !fits(&self) {
            self = Self { name_from_steam: self.name_from_steam, ..Self::default() };
        }
        serde_json::to_value(&self).unwrap_or_default()
    }

    /// Loadouts of this computer stay beside those that came; of two with one name the one that
    /// came keeps it.
    fn unpack(self, online: &mut OnlineState, lobby: &mut LobbyState) {
        for (mode, maps) in TeamSize::AUTOMATCH.into_iter().filter_map(|mode| Some((mode, self.vetoes.get(mode.label())?))) {
            online.am_vetoes.insert(mode, maps.clone());
        }
        if self.loadouts.is_empty() {
            return;
        }
        let here = std::mem::replace(&mut lobby.profiles.profiles, self.loadouts);
        for mut profile in here {
            let same = lobby.profiles.profiles.iter().find(|came| came.name == profile.name);
            if same == Some(&profile) || profile.loadouts.is_empty() {
                continue;
            }
            if same.is_some() {
                profile.name = format!("{} (old)", profile.name.chars().take(super::NAME_CHARS - 6).collect::<String>());
            }
            lobby.profiles.profiles.push(profile);
        }
        lobby.profiles.active_profile = self.active_profile;
        lobby.profiles.normalize();
        lobby.loadout_faction = None;
        super::reconcile_loadout(lobby);
    }
}

/// *Generate Device Code*.
fn give(online: &mut OnlineState, lobby: &mut LobbyState) {
    let Some(identity) = lobby.identity.clone() else {
        return online.devices.end(Side::Give, "This computer could not keep a player key, so there is nothing to take along.", false);
    };
    if lobby.has_default_name() {
        return online.devices.end(Side::Give, DevicePairingRefusal::NotVerified.text(), false);
    }
    take_back(online);
    keep_matchmaker(online, lobby);
    let bundle = DeviceBundle {
        identity,
        display_name: lobby.player_name.clone(),
        settings: Carried::of(online, lobby).written(),
    };
    online.devices.note = None;
    online.devices.step = Step::Sealing(off_the_frame(move || bundle.seal()));
}

/// The player does not want the code any more.
fn take_back(online: &mut OnlineState) {
    if matches!(online.devices.step, Step::Offered { .. } | Step::Shown { .. }) && online.devices.can_pair {
        send_mm(online, DirectoryMsg::WithdrawDevicePairing);
    }
    online.devices.step = Step::Idle;
}

/// What keeps the player from becoming somebody else right now.
fn occupied(online: &OnlineState, lobby: &LobbyState) -> bool {
    !lobby.open
        || lobby.session_view.is_some()
        || !matches!(lobby.net, NetMode::Offline)
        || online.has_room()
        || online.searching()
        || online.joining_found_match()
        || online.social.party.is_some()
}

/// The player entered a code.
fn take(online: &mut OnlineState, lobby: &mut LobbyState, typed: &str) {
    let Some(code) = DeviceCode::parse(typed) else {
        let why = "That is no device code: it has 12 letters and digits, and never 0, O, 1, I or L.";
        return online.devices.end(Side::Take, why, false);
    };
    if occupied(online, lobby) {
        return online.devices.end(Side::Take, "Leave your lobby, party or search first, then enter the code.", false);
    }
    take_back(online);
    keep_matchmaker(online, lobby);
    online.devices.note = None;
    online.devices.step = Step::Deriving(off_the_frame(move || code.keys()));
}

fn server_ready(online: &OnlineState, for_side: Side, since: Instant, now: Instant) -> Ready {
    let connected = online.am_client.as_ref().is_some_and(|client| client.is_connected());
    if !connected && !online.dialing() {
        return Ready::Never(format!("No server answered at {}. Codes need one.", online.matchmaker));
    }
    if online.devices.heard && !online.devices.can_pair {
        return Ready::Never("This server does not know device codes yet.".into());
    }
    if online.devices.can_pair {
        match (&online.auth.state, for_side) {
            (_, Side::Take) | (AuthState::Verified { .. }, _) => return Ready::Yes,
            (AuthState::Failed(why), _) => return Ready::Never(format!("The server does not know you: {why}")),
            _ => {}
        }
    }
    if now.saturating_duration_since(since) < ANSWER_WITHIN { Ready::NotYet } else { Ready::Never(NO_ANSWER.into()) }
}

const NO_ANSWER: &str = "The server did not answer. Try again.";
const LOST_WORK: &str = "The code could not be worked out on this computer.";

/// Go on with what is under way.
fn poll(online: &mut OnlineState, now: Instant) {
    let late = |since: Instant| now.saturating_duration_since(since) >= ANSWER_WITHIN;
    let step = match std::mem::take(&mut online.devices.step) {
        Step::Sealing(work) => match work.try_recv() {
            Err(TryRecvError::Empty) => Step::Sealing(work),
            Ok(Ok((code, sealed))) => Step::Sealed(code, sealed, now),
            Ok(Err(why)) => return online.devices.end(Side::Give, format!("No code could be made ({why})."), false),
            Err(TryRecvError::Disconnected) => return online.devices.end(Side::Give, LOST_WORK, false),
        },
        Step::Sealed(code, sealed, since) => match server_ready(online, Side::Give, since, now) {
            Ready::NotYet => Step::Sealed(code, sealed, since),
            Ready::Never(why) => return online.devices.end(Side::Give, why, false),
            Ready::Yes => {
                let SealedBundle { lookup_hex, sealed_hex } = sealed;
                send_mm(online, DirectoryMsg::OfferDevicePairing { lookup_hex: lookup_hex.clone(), sealed_hex });
                Step::Offered { code, lookup_hex, since: now }
            }
        },
        Step::Offered { since, .. } if late(since) => return online.devices.end(Side::Give, NO_ANSWER, false),
        Step::Shown { until, .. } if now >= until => {
            return online.devices.end(Side::Give, "The code has run out. Nobody used it.", false);
        }
        Step::Deriving(work) => match work.try_recv() {
            Err(TryRecvError::Empty) => Step::Deriving(work),
            Ok(Ok(keys)) => Step::Derived(keys, now),
            Ok(Err(why)) => return online.devices.end(Side::Take, format!("{LOST_WORK} ({why})"), false),
            Err(TryRecvError::Disconnected) => return online.devices.end(Side::Take, LOST_WORK, false),
        },
        Step::Derived(keys, since) => match server_ready(online, Side::Take, since, now) {
            Ready::NotYet => Step::Derived(keys, since),
            Ready::Never(why) => return online.devices.end(Side::Take, why, false),
            Ready::Yes => {
                send_mm(online, DirectoryMsg::RedeemDevicePairing { lookup_hex: keys.lookup_hex().to_string() });
                Step::Asked(keys, now)
            }
        },
        Step::Asked(_, since) if late(since) => return online.devices.end(Side::Take, NO_ANSWER, false),
        step => step,
    };
    online.devices.step = step;
}

/// What the matchmaker says about computers and codes. Gives back what is about something else.
pub(super) fn apply_message(online: &mut OnlineState, lobby: &mut LobbyState, msg: DirectoryMsg) -> Option<DirectoryMsg> {
    online.devices.heard = true;
    match msg {
        DirectoryMsg::Features { features } => {
            online.devices.can_pair = features.iter().any(|feature| feature == DEVICE_PAIRING_FEATURE);
        }
        DirectoryMsg::Account { account_key, devices } => {
            lobby.learn_account(&account_key);
            online.devices.linked = Some(devices);
        }
        DirectoryMsg::DevicePairingOffered { lookup_hex: of, expires_in_secs } => {
            online.devices.step = match std::mem::take(&mut online.devices.step) {
                Step::Offered { code, lookup_hex, .. } if lookup_hex == of => {
                    let good_for = Duration::from_secs(expires_in_secs.into()).min(DEVICE_CODE_TTL);
                    Step::Shown { code, lookup_hex, until: Instant::now() + good_for }
                }
                step => step,
            };
        }
        DirectoryMsg::DevicePairingTaken { lookup_hex: of } => {
            if let Step::Offered { lookup_hex, .. } | Step::Shown { lookup_hex, .. } = &online.devices.step
                && *lookup_hex == of
            {
                online.devices.end(Side::Give, "Done: the other computer has fetched your player.", true);
            }
        }
        DirectoryMsg::DevicePairingBundle { lookup_hex, sealed_hex } => {
            match std::mem::take(&mut online.devices.step) {
                Step::Asked(keys, _) if keys.lookup_hex() == lookup_hex => {
                    match keys.open(&sealed_hex).and_then(|bundle| become_player(online, lobby, bundle)) {
                        Ok(line) => online.devices.say(Side::Take, line, true),
                        Err(why) => online.devices.say(Side::Take, why, false),
                    }
                }
                step => online.devices.step = step,
            }
        }
        DirectoryMsg::DevicePairingRefused { reason } => match online.devices.step {
            Step::Offered { .. } => online.devices.end(Side::Give, reason.text(), false),
            Step::Asked(..) => online.devices.end(Side::Take, reason.text(), false),
            _ => {}
        },
        other => return Some(other),
    }
    None
}

/// Be the player in `bundle` from now on. Returns what to tell them.
fn become_player(online: &mut OnlineState, lobby: &mut LobbyState, bundle: DeviceBundle) -> Result<String, String> {
    const AGAIN: &str = "Make a new code on the other computer and try again.";
    let DeviceBundle { identity, display_name, settings } = bundle;
    if lobby.pubkey_hex().as_ref() == Some(&identity.pubkey_hex()) {
        return Ok("This computer is that player already.".into());
    }
    let dir = key_dir(online).ok_or_else(|| format!("This computer has no folder for the player key. {AGAIN}"))?;
    let backup = identity.install_in(&dir).map_err(|err| format!("The key could not be saved ({err:#}). {AGAIN}"))?;
    lobby.identity = Some(Arc::clone(&identity));
    lobby.profiles.account = None;
    let carried: Carried = serde_json::from_value(settings).unwrap_or_default();
    let from_steam = carried.name_from_steam;
    carried.unpack(online, lobby);
    lobby.become_known_as(&display_name, from_steam);

    // All that was asked for and answered so far is the other player's.
    online.am_client = None;
    online.auth = PlayerAuth::default();
    online.forget_player();
    keep_matchmaker(online, lobby);
    super::profile_setup::look_up_link(online, lobby);
    online.site.ask_own(lobby);

    let (name, _) = super::own_tag::own_tag(lobby).unwrap_or_default();
    let kept = backup.as_deref().and_then(|path| path.file_name()).map(|file| file.to_string_lossy());
    let kept = kept.map(|file| format!(" The player it was before is kept in {file}.")).unwrap_or_default();
    Ok(format!("This computer plays as {name} now.{kept}"))
}

// ---------------------------------------------------------------------------------------
// UI
// ---------------------------------------------------------------------------------------

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeviceButton {
    /// Makes a code. The code stands on it then, and it does nothing.
    Generate,
    Copy,
    Cancel,
    /// The field for another computer's code.
    Enter,
    /// Takes the code in the field.
    Link,
    /// Opens the community site's page where computers are removed.
    Manage,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeviceText {
    /// A computer of the account.
    Line(usize),
    /// What a code does, how long it is good for, or what went wrong.
    Give,
    Code,
    Copy,
    Take,
    Field,
}

/// The right half of the Profile tab.
pub(crate) fn spawn_devices(page: &mut ChildSpawnerCommands<'_>) {
    page.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(7.0) }).with_children(|p| {
        p.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(8.0) }).with_children(|head| {
            text(head, "LINKED DEVICES", 15.0, BRASS, None, ());
            press(head, DeviceButton::Manage, "MANAGE DEVICES", ThemedButton::Link, Val::Px(150.0), 20.0, 15.0, ());
        });
        for line in 0..LINES {
            text(p, "", 14.0, PAPER, None, DeviceText::Line(line));
        }
        hairline(p);
        text(p, "LINK ANOTHER DEVICE", 15.0, BRASS, None, ());
        p.spawn(row(8.0)).with_children(|r| {
            let full = Val::Percent(100.0);
            // The code is there to be read across a desk.
            r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() })
                .with_children(|r| button(r, DeviceButton::Generate, "", (DeviceText::Code, Face::Strong), full, 44.0, 20.0, ROW_BG, BRASS));
            for (kind, label, role) in [(DeviceButton::Copy, "COPY", Some(DeviceText::Copy)), (DeviceButton::Cancel, "CANCEL", None)] {
                let kind = (kind, ThemedButton::Tool);
                match role {
                    Some(role) => button(r, kind, label, role, Val::Px(84.0), 44.0, 16.0, ROW_BG, BRASS_DIM),
                    None => button(r, kind, label, (), Val::Px(84.0), 44.0, 16.0, ROW_BG, BRASS_DIM),
                }
            }
        });
        text(p, "", 13.0, PAPER, None, DeviceText::Give);
        p.spawn(row(8.0)).with_children(|r| {
            let full = Val::Percent(100.0);
            r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() })
                .with_children(|r| button(r, DeviceButton::Enter, "", (DeviceText::Field, Face::Strong), full, 44.0, 20.0, ROW_BG, BRASS));
            button(r, (DeviceButton::Link, ThemedButton::Tool), "LINK", (), Val::Px(84.0), 44.0, 16.0, ROW_BG, BRASS);
        });
        text(p, "", 13.0, PAPER, None, DeviceText::Take);
    });
}

/// Clicks, typing and the steps that follow from them.
pub(crate) fn drive_devices(
    mut lobby: ResMut<LobbyState>,
    mut online: ResMut<OnlineState>,
    options: Option<Res<OptionsModalState>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut copied: Local<Option<(bool, Instant)>>,
    clicks: Query<(&DeviceButton, &Interaction), Changed<Interaction>>,
    mut labels: Query<(&DeviceText, &mut Text)>,
) {
    let now = Instant::now();
    let (lobby, online) = (&mut *lobby, &mut *online);
    for (button, _) in clicks.iter().filter(|(_, i)| **i == Interaction::Pressed) {
        match button {
            DeviceButton::Generate if online.devices.busy().is_none() => give(online, lobby),
            DeviceButton::Generate | DeviceButton::Enter | DeviceButton::Link if online.devices.busy().is_some() => {}
            DeviceButton::Generate => {}
            DeviceButton::Copy => {
                if let Some(code) = online.devices.shown_code() {
                    *copied = Some((crate::startup::write_clipboard(&code.shown()), now));
                }
            }
            DeviceButton::Cancel => take_back(online),
            DeviceButton::Enter if lobby.open && !lobby.typing_device_code() => {
                online.devices.note = None;
                lobby.type_device_code();
            }
            DeviceButton::Enter => {}
            DeviceButton::Link => {
                if lobby.typing_device_code() {
                    super::commit_text_edit(lobby);
                }
            }
            DeviceButton::Manage => {
                let opened = community_origin().map(|origin| crate::bug_report::open_in_browser(&format!("{origin}{MANAGE_PAGE}")));
                if let Some(Err(err)) = opened {
                    online.devices.say(Side::Give, format!("No browser opened ({err})."), false);
                }
            }
        }
    }
    if lobby.typing_device_code() {
        let pasted = keys.is_some_and(|keys| {
            let ctrl = [KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::SuperLeft, KeyCode::SuperRight];
            keys.any_pressed(ctrl) && keys.just_pressed(KeyCode::KeyV)
        });
        if let Some(text) = pasted.then(crate::startup::read_clipboard).flatten() {
            lobby.text_buffer.clear();
            push_code_text(&mut lobby.text_buffer, &text);
        }
        if options.is_some_and(|o| !o.open || o.tab != OptionsTab::Profile) {
            // Nobody sees the field any more.
            super::escape_stack::cancel_text_edit(lobby);
        }
    }
    if let Some(code) = lobby.code_entered.take() {
        take(online, lobby, &code);
    }
    poll(online, now);
    copied.take_if(|(_, at)| at.elapsed() >= TOLD_FOR);
    for (kind, mut label) in &mut labels {
        if *kind == DeviceText::Copy {
            set_text(&mut label, match *copied {
                None => "COPY",
                Some((true, _)) => "COPIED",
                Some((false, _)) => "FAILED",
            }.into());
        }
    }
}

/// When a computer was online last, in words.
fn last_online(unix: u64, now: u64) -> String {
    match now.saturating_sub(unix) / 86_400 {
        _ if unix == 0 => "not online yet".into(),
        0 => "online today".into(),
        1 => "last online yesterday".into(),
        days => format!("last online {days} days ago"),
    }
}

/// The computers, a line each, and whether the player sits at it.
fn device_lines(online: &OnlineState, lobby: &LobbyState, unix_now: u64) -> Vec<(String, bool)> {
    let alone = |line: &str| vec![(line.to_string(), false)];
    if lobby.identity.is_none() {
        return alone("This computer could not keep a player key.");
    }
    match online.devices.linked.as_deref() {
        None => alone("Your devices show here once a server answers."),
        Some([]) => alone("Only this computer plays as you so far."),
        Some(devices) => {
            let line = |device: &DeviceView| {
                let label: String = clean_name(&sanitize_display_name(&device.label)).chars().take(24).collect();
                let label = if label.is_empty() { "Computer".into() } else { label };
                let seen = if device.this_one { "this computer".into() } else { last_online(device.last_seen_unix, unix_now) };
                (format!("{label}  |  {seen}"), device.this_one)
            };
            // The one in use is always among those shown.
            let mut sorted: Vec<&DeviceView> = devices.iter().collect();
            sorted.sort_by_key(|device| !device.this_one);
            let shown = if sorted.len() > LINES { LINES - 1 } else { LINES };
            let mut lines: Vec<(String, bool)> = sorted.iter().take(shown).map(|device| line(device)).collect();
            if sorted.len() > shown {
                lines.push((format!("and {} more", sorted.len() - shown), false));
            }
            lines
        }
    }
}

/// What stands under the code.
fn give_line(online: &OnlineState, now: Instant) -> (String, Color) {
    let devices = &online.devices;
    if let Step::Shown { until, .. } = devices.step {
        let left = until.saturating_duration_since(now).as_secs();
        let line = format!(
            "Good for {}:{:02}, once. Enter it on your other computer, and show it to nobody else: whoever has it can play as you.",
            left / 60,
            left % 60
        );
        return (line, PAPER);
    }
    if devices.busy() == Some(Side::Give) {
        return ("Your key is encrypted here. The server cannot read it.".into(), MUTED);
    }
    if let Some((Side::Give, line, good)) = &devices.note {
        return (line.clone(), if *good { GOOD } else { BAD });
    }
    let line = if online.steam_linked() {
        "Easiest is Link Steam Account on the other computer: you can remove it again later. A code works without Steam."
    } else {
        "A code brings your name, rating, friends, messages and loadouts to another computer. No Steam needed."
    };
    (line.into(), PAPER)
}

/// What stands under the field for a code.
fn take_line(online: &OnlineState, lobby: &LobbyState) -> (String, Color) {
    let devices = &online.devices;
    if lobby.typing_device_code() {
        let line = "Type the code of your other computer, or press Ctrl+V. This one then plays as that player; its own is kept in a file.";
        return (line.into(), PAPER);
    }
    if devices.busy() == Some(Side::Take) {
        return ("Fetching your player...".into(), MUTED);
    }
    match &devices.note {
        Some((Side::Take, line, good)) => (line.clone(), if *good { GOOD } else { BAD }),
        _ => ("With a code from the computer you play on already.".into(), PAPER),
    }
}

/// What the right half of the Profile tab shows.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_devices_ui(
    lobby: Res<LobbyState>,
    online: Res<OnlineState>,
    mut buttons: Query<(&DeviceButton, &Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor)>,
    mut texts: Query<(&DeviceText, &mut Text, &mut TextColor, &mut Node), Without<DeviceButton>>,
) {
    let devices = &online.devices;
    let (code, busy, typing) = (devices.shown_code(), devices.busy(), lobby.typing_device_code());
    for (kind, interaction, mut node, mut bg, mut edge) in &mut buttons {
        let (there, fill, border) = match kind {
            DeviceButton::Generate if code.is_some() => (true, FIELD_BG, BRASS),
            DeviceButton::Generate => (true, ROW_BG, if busy.is_some() { BRASS_DIM } else { BRASS }),
            DeviceButton::Copy => (code.is_some(), ROW_BG, BRASS_DIM),
            DeviceButton::Cancel => (busy == Some(Side::Give), ROW_BG, BRASS_DIM),
            DeviceButton::Enter if typing => (true, FIELD_BG, BRASS),
            DeviceButton::Enter => (true, ROW_BG, BRASS_DIM),
            DeviceButton::Link => (typing, ROW_BG, BRASS),
            DeviceButton::Manage => continue,
        };
        set_display(&mut node, there);
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    let unix_now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs());
    let lines = device_lines(&online, &lobby, unix_now);
    for (kind, mut label, mut color, mut node) in &mut texts {
        let (line, want) = match kind {
            DeviceText::Line(i) => {
                let line = lines.get(*i);
                set_display(&mut node, line.is_some());
                line.map_or_else(Default::default, |(line, here)| (line.clone(), if *here { GOOD } else { PAPER }))
            }
            DeviceText::Code => match (code, busy) {
                (Some(code), _) => (code.shown(), BRASS),
                (None, Some(Side::Give)) => ("MAKING A CODE...".into(), MUTED),
                _ => ("GENERATE DEVICE CODE".into(), BUTTON_TEXT),
            },
            DeviceText::Field if typing => (format!("{}_", in_groups(&lobby.text_buffer)), BRASS),
            DeviceText::Field => ("ENTER DEVICE CODE".into(), if busy.is_some() { MUTED } else { BUTTON_TEXT }),
            DeviceText::Give => give_line(&online, Instant::now()),
            DeviceText::Take => take_line(&online, &lobby),
            DeviceText::Copy => continue,
        };
        set_text(&mut label, line);
        set_color(&mut color, want);
    }
}

/// Three linked computers and, with `code`, a made-up code on the screen, for the tour.
pub(crate) fn stage_devices_demo(online: &mut OnlineState, code: bool) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs());
    let device = |label: &str, days: u64, this_one: bool| DeviceView {
        label: label.into(),
        added_unix: now - 40 * 86_400,
        last_seen_unix: now - days * 86_400,
        this_one,
    };
    online.devices.linked = Some(vec![device("Windows PC", 0, true), device("Linux PC", 1, false), device("Windows PC", 23, false)]);
    online.link_status =
        Some(super::profile_setup::LinkStatus { steam_linked: true, coh2_imported_rank: Some(14), ..default() });
    // The site does not know the tour's player: its answer would replace the staged one.
    online.link_watch = Some(super::profile_setup::LinkWatch::quiet());
    online.devices.note = None;
    online.devices.step = match DeviceCode::parse("H7KM-2WQP-9XRT").filter(|_| code) {
        Some(code) => Step::Shown { code, lookup_hex: String::new(), until: Instant::now() + DEVICE_CODE_TTL },
        None => Step::Idle,
    };
}

/// The field for a code, half filled in, for the tour.
pub(crate) fn stage_code_entry_demo(lobby: &mut LobbyState) {
    lobby.type_device_code();
    push_code_text(&mut lobby.text_buffer, "H7KM2WQ");
}

#[cfg(test)]
#[path = "devices_tests.rs"]
mod tests;
