//! What the Options window changes is seen at once and written down only when the player saves.
//!
//! While the window is open, [`GameOptions`] carries the options its file holds
//! ([`OptionsDraft`]), and [`GameOptions::save`] writes those: any other part of the program may
//! change an option and save, and the player's unsaved edits stay out of the file. What others
//! change meanwhile is kept on *Discard*, too. The display name and the camera facing, which
//! are in the player's profile, are held back by the lobby the same way
//! ([`LobbyState::hold_profile`]).

use std::borrow::Cow;

use bevy::app::AppExit;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use serde_json::{Map, Value};

use crate::accessibility::{AccessibilitySettings, ColorPalette};
use crate::chat_ping::ChatModeration;
use crate::gui::OptionsModalState;
use crate::keybinds::KeybindConfig;
use crate::lobby::{GameOptions, LobbyState};
use crate::menu_themes::MenuThemes;

/// The options without the edits of an open Options window. It is no option itself: two
/// [`GameOptions`] with the same values are equal whatever this holds.
#[derive(Debug, Clone, Default)]
pub(crate) struct OptionsDraft(Option<Box<Held>>);

#[derive(Debug, Clone)]
struct Held {
    /// What the file holds.
    file: GameOptions,
    /// The options as the window left them. What differs from them was changed elsewhere.
    seen: GameOptions,
}

impl PartialEq for OptionsDraft {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Held {
    /// What belongs in the file when the options are `now`.
    fn on_file(&self, now: &GameOptions) -> GameOptions {
        if *now == self.seen {
            return self.file.clone();
        }
        let fields = |options: &GameOptions| match serde_json::to_value(options) {
            Ok(Value::Object(fields)) => fields,
            _ => Map::new(),
        };
        let (mut file, seen) = (fields(&self.file), fields(&self.seen));
        file.extend(fields(now).into_iter().filter(|(name, value)| seen.get(name) != Some(value)));
        serde_json::from_value(Value::Object(file)).unwrap_or_else(|_| self.file.clone())
    }
}

impl GameOptions {
    fn bare(&self) -> Self {
        Self { draft: OptionsDraft(None), ..self.clone() }
    }

    /// From now on [`Self::save`] leaves out what the Options window changes.
    pub(crate) fn hold_draft(&mut self) {
        self.draft.0 = Some(Box::new(Held { file: self.bare(), seen: self.bare() }));
    }

    /// What [`Self::save`] writes.
    pub(crate) fn on_file(&self) -> Cow<'_, Self> {
        self.draft.0.as_ref().map_or(Cow::Borrowed(self), |held| Cow::Owned(held.on_file(self)))
    }

    /// Take over what was changed elsewhere since the window last looked.
    fn follow_others(&mut self) {
        if self.draft.0.as_ref().is_some_and(|held| held.seen != *self) {
            self.draft.0 = Some(Box::new(Held { file: self.on_file().into_owned(), seen: self.bare() }));
        }
    }

    /// The window made the last changes.
    fn note_window_edit(&mut self) {
        if self.draft.0.as_ref().is_some_and(|held| held.seen != *self) {
            let seen = self.bare();
            if let Some(held) = &mut self.draft.0 {
                held.seen = seen;
            }
        }
    }

    fn has_unsaved(&self) -> bool {
        self.draft.0.is_some() && *self.on_file() != *self
    }

    fn drop_edits(&mut self) {
        *self = self.on_file().into_owned();
    }

    /// Retail "Reset to defaults". The place of the second-monitor map is not in the Options window
    /// and stays.
    pub(crate) fn reset(&mut self) {
        let draft = std::mem::take(&mut self.draft);
        let second_map_place = self.second_map_place.take();
        *self = Self { draft, second_map_place, ..Self::default() };
    }
}

/// What the Options window changes and neither [`GameOptions`] nor the profile holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OtherSettings {
    palette: Option<ColorPalette>,
    profanity_filter: bool,
    export_match_stats: bool,
}

impl OtherSettings {
    /// `now` with the switches as the file has them.
    pub(crate) fn chat_on_file(&self, now: &ChatModeration) -> ChatModeration {
        ChatModeration {
            profanity_filter: self.profanity_filter,
            export_match_stats: self.export_match_stats,
            ..now.clone()
        }
    }
}

/// Everything the Options window changes.
#[derive(SystemParam)]
pub struct OptionsEdits<'w> {
    pub(crate) options: ResMut<'w, GameOptions>,
    pub(crate) palette: Option<ResMut<'w, AccessibilitySettings>>,
    pub(crate) chat: Option<ResMut<'w, ChatModeration>>,
    pub(crate) wallpapers: Option<ResMut<'w, MenuThemes>>,
    lobby: Option<ResMut<'w, LobbyState>>,
}

impl OptionsEdits<'_> {
    fn others(&self) -> OtherSettings {
        let chat = self.chat.as_deref().unwrap_or(ChatModeration::untouched());
        OtherSettings {
            palette: self.palette.as_ref().map(|p| p.palette()),
            profanity_filter: chat.profanity_filter,
            export_match_stats: chat.export_match_stats,
        }
    }

    /// Whether the menu shows, not a match.
    pub(crate) fn in_menu(&self) -> bool {
        self.lobby.as_ref().is_some_and(|lobby| lobby.open)
    }

    /// Every frame of the open window, before it changes anything: remember how everything is
    /// when it opens, and later what the rest of the program changed.
    pub(crate) fn follow(&mut self, modal: &mut OptionsModalState) {
        // Bookkeeping, and no change of an option.
        let options = self.options.bypass_change_detection();
        if modal.before.is_some() {
            options.follow_others();
            return;
        }
        options.hold_draft();
        if let Some(lobby) = &mut self.lobby {
            lobby.bypass_change_detection().hold_profile();
        }
        modal.before = Some(self.others());
    }

    /// After the window's own changes: whether anything is not saved yet.
    pub(crate) fn note(&mut self, modal: &mut OptionsModalState) {
        self.options.bypass_change_detection().note_window_edit();
        let dirty = self.unsaved(modal);
        if modal.dirty != dirty {
            modal.dirty = dirty;
        }
    }

    fn unsaved(&self, modal: &OptionsModalState) -> bool {
        modal.before.is_some_and(|before| before != self.others())
            || self.options.has_unsaved()
            || self.lobby.as_ref().is_some_and(|lobby| lobby.profile_edited())
    }

    /// The name being typed on the Profile tab counts as entered.
    pub(crate) fn finish_name(&mut self) {
        // Looked at first: a change of the lobby is told to all who watch it.
        if let Some(lobby) = self.lobby.as_mut().filter(|lobby| lobby.typing_name()) {
            lobby.finish_name();
        }
    }

    /// The player saves: `false`, with the reason in [`OptionsModalState::save_failed`], when a
    /// file cannot be written. The changes are in use and still count as unsaved then.
    pub(crate) fn save(&mut self, modal: &mut OptionsModalState) -> bool {
        self.finish_name();
        self.note(modal);
        let options = self.options.bypass_change_detection();
        let mut failed = None;
        if options.has_unsaved() {
            match options.save_all() {
                Ok(()) => options.hold_draft(),
                Err(e) => failed = Some(e.to_string()),
            }
        }
        if let (None, Some(palette), Some(before)) = (&failed, &self.palette, &mut modal.before)
            && before.palette != Some(palette.palette())
        {
            match palette.save() {
                Ok(()) => before.palette = Some(palette.palette()),
                Err(e) => failed = Some(e.to_string()),
            }
        }
        modal.save_failed = failed.map(|why| format!("Save failed: {why}"));
        modal.save_failed.is_none()
    }

    /// The window is closed: what is being typed counts, and what is not saved yet is written.
    /// `persist_chat_settings` sees to its own file once the window no longer holds it back.
    pub(crate) fn close(&mut self, modal: &mut OptionsModalState) {
        self.follow(modal);
        if let Some(secs) = crate::gui::take_typed_afk(&mut modal.typed_afk) {
            self.options.afk_ai_takeover_secs = secs;
        }
        self.finish_name();
        self.note(modal);
        let options = self.options.bypass_change_detection();
        let changed = options.has_unsaved();
        options.draft = OptionsDraft(None);
        if changed {
            options.save();
        }
        if let Some(palette) = &self.palette
            && modal.before.is_some_and(|before| before.palette != Some(palette.palette()))
            && let Err(e) = palette.save()
        {
            warn!("the colorblind palette could not be saved: {e}");
        }
        if let Some(lobby) = &mut self.lobby {
            lobby.bypass_change_detection().keep_profile();
        }
        modal.forget();
    }

    /// Put everything back as it was when the window opened.
    pub(crate) fn discard(&mut self, modal: &mut OptionsModalState) {
        if self.options.has_unsaved() {
            self.options.drop_edits();
        }
        self.options.bypass_change_detection().draft = OptionsDraft(None);
        if let Some(before) = modal.before {
            if let (Some(settings), Some(palette)) = (&mut self.palette, before.palette)
                && settings.palette() != palette
            {
                settings.choose(palette);
            }
            if let Some(chat) = self.chat.as_mut().filter(|chat| before.chat_on_file(chat) != ***chat) {
                **chat = before.chat_on_file(chat);
            }
        }
        if let Some(lobby) = &mut self.lobby {
            lobby.drop_profile_edits();
        }
        modal.forget();
    }
}

/// The game quits with Options or Hotkeys open: what was changed in them is kept, as when
/// anything else but the player closes the window.
pub(crate) fn save_edits_on_exit(
    mut exits: MessageReader<AppExit>,
    mut edits: OptionsEdits,
    modal: Option<ResMut<OptionsModalState>>,
    keybinds: Option<ResMut<KeybindConfig>>,
) {
    if exits.read().last().is_none() {
        return;
    }
    if let Some(mut modal) = modal.filter(|modal| modal.before.is_some()) {
        edits.close(&mut modal);
    }
    if let Some(mut keybinds) = keybinds.filter(|keys| keys.is_edited()) {
        keybinds.keep_edits();
    }
}

#[cfg(test)]
#[path = "options_draft_tests.rs"]
pub(crate) mod tests;
