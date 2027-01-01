//! The player's own `Name#1234`, for telling friends whom to add.
//!
//! Several players may have the same display name; the four digits come from the player's key (of their account, [`LobbyState::player_key`]) and
//! say which of them is meant ([`poz2_net::discriminator_from_pubkey`]). The line stands at the
//! head of the friends drawer and under the name in Options, Profile, with a quiet button that
//! copies it. Without a key, or a name of one's own, there is nobody to tell apart and no line.

use std::time::{Duration, Instant};

use bevy::prelude::*;

use super::friends_ui::press;
use super::widgets::{row, set_text, text};
use super::{LobbyState, MUTED, PAPER, set_display};
use crate::player_cards::name_and_tag;
use crate::player_names::clip_name;
use crate::ui_button::Interaction;
use crate::ui_theme::{Face, ThemedButton};

/// How long the button says what became of the click.
const TOLD_FOR: Duration = Duration::from_secs(2);

/// The player's name and the digits behind it.
pub(crate) fn own_tag(lobby: &LobbyState) -> Option<(String, String)> {
    if lobby.has_default_name() {
        return None;
    }
    let tag = poz2_net::discriminator_from_pubkey(&lobby.player_key()?)?;
    Some((lobby.player_name.trim().to_string(), tag))
}

#[derive(Component)]
pub(crate) struct OwnTagLine;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnTagText {
    Name,
    Tag,
    Copy,
}

#[derive(Component)]
pub(crate) struct CopyOwnTag;

/// The line, with a name of `size`.
pub(crate) fn spawn_own_tag(parent: &mut ChildSpawnerCommands<'_>, size: f32) {
    let line = Node { width: Val::Percent(100.0), display: Display::None, ..row(8.0) };
    parent.spawn((OwnTagLine, line)).with_children(|line| {
        line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), align_items: AlignItems::Baseline, ..row(0.0) })
            .with_children(|who| {
                text(who, "", size, PAPER, None, (OwnTagText::Name, Face::Strong));
                text(who, "", size, MUTED, None, (OwnTagText::Tag, Face::Strong));
            });
        press(line, CopyOwnTag, "COPY", ThemedButton::Link, Val::Px(76.0), 26.0, 15.0, OwnTagText::Copy);
    });
}

/// Fill the lines in and copy the name on a click.
pub(crate) fn sync_own_tag(
    lobby: Res<LobbyState>,
    mut told: Local<Option<(&'static str, Instant)>>,
    clicks: Query<&Interaction, (With<CopyOwnTag>, Changed<Interaction>)>,
    mut lines: Query<&mut Node, With<OwnTagLine>>,
    mut texts: Query<(&OwnTagText, &mut Text)>,
) {
    let own = own_tag(&lobby);
    if let Some((name, tag)) = own.as_ref().filter(|_| clicks.iter().any(|i| *i == Interaction::Pressed)) {
        let copied = crate::startup::write_clipboard(&format!("{name}#{tag}"));
        *told = Some((if copied { "COPIED" } else { "FAILED" }, Instant::now()));
    }
    told.take_if(|(_, at)| at.elapsed() >= TOLD_FOR);
    for mut node in &mut lines {
        set_display(&mut node, own.is_some());
    }
    let Some((name, tag)) = own else { return };
    let (name, tag) = name_and_tag(&clip_name(&name, 26), Some(&tag));
    for (part, mut label) in &mut texts {
        set_text(&mut label, match part {
            OwnTagText::Name => name.clone(),
            OwnTagText::Tag => tag.clone(),
            OwnTagText::Copy => told.map_or("COPY", |(word, _)| word).to_string(),
        });
    }
}

/// A player with a name and a key of their own, for the tour.
pub(crate) fn stage_own_tag_demo(lobby: &mut LobbyState) {
    lobby.player_name = "Miller".into();
    if lobby.identity.is_none() {
        lobby.identity = poz2_net::PlayerIdentity::generate().ok().map(std::sync::Arc::new);
    }
}

/// Somebody else of the same name in the lobby, for the tour.
pub(crate) fn stage_namesakes_in_lobby(lobby: &mut LobbyState) {
    let own = own_tag(lobby).map_or_else(|| "4821".into(), |(_, tag)| tag);
    for (slot, tag) in lobby.lobby.slots.iter_mut().zip([own.as_str(), "0937"]) {
        slot.controller = poz2_net::SlotController::Human { name: format!("Miller#{tag}"), connected: true };
    }
}

#[cfg(test)]
#[path = "own_tag_tests.rs"]
mod tests;
