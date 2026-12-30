//! The question a settings window asks before it closes on changes that are not saved: Save,
//! Discard or Keep Editing.
//!
//! It is the last child of its window's root, over the panel, so it hides with the window and
//! needs no place of its own in the z-order. Options and Hotkeys each have one and answer it
//! themselves; what a choice does is theirs.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;

use crate::lobby::{BRASS, GO, GO_EDGE, MUTED, PAPER, ROW_BG, STEEL_EDGE, button_hover_style};
use crate::ui_theme::{DarkGround, ThemedButton};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::NoChrome;

/// The window a prompt belongs to.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnsavedIn {
    Options,
    Hotkeys,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnsavedChoice {
    Save,
    Discard,
    KeepEditing,
}

/// The sheet over the whole window while the question stands.
#[derive(Component)]
pub(crate) struct UnsavedPromptRoot;

/// The card with the question.
#[derive(Component)]
pub(crate) struct UnsavedPromptCard;

const SLATE: Color = crate::gui::OPTIONS_SLATE;

pub(crate) fn spawn_unsaved_prompt(root: &mut ChildSpawnerCommands<'_>, window: UnsavedIn) {
    root.spawn((
        UnsavedPromptRoot,
        window,
        DarkGround,
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::srgba(0.01, 0.012, 0.014, 0.66)),
        FocusPolicy::Block,
    ))
    .with_children(|sheet| {
        sheet
            .spawn((
                UnsavedPromptCard,
                NoChrome,
                Node {
                    width: Val::Px(500.0),
                    max_width: Val::Percent(94.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(SLATE),
                BorderColor::all(BRASS.with_alpha(0.45)),
            ))
            .with_children(|card| {
                let mut line = |words: &str, size: f32, color: Color| {
                    card.spawn((Text::new(words), TextFont { font_size: FontSize::Px(size), ..default() }, TextColor(color)));
                };
                line("Unsaved changes", 18.0, BRASS);
                line("Save your changes before closing, or go back to how it was?", 13.0, MUTED);
                card.spawn(Node { column_gap: Val::Px(8.0), margin: UiRect::top(Val::Px(6.0)), ..default() })
                    .with_children(|buttons| {
                        for (choice, label) in [
                            (UnsavedChoice::Save, "Save Changes"),
                            (UnsavedChoice::Discard, "Discard Changes"),
                            (UnsavedChoice::KeepEditing, "Keep Editing"),
                        ] {
                            spawn_choice(buttons, window, choice, label);
                        }
                    });
            });
    });
}

fn spawn_choice(parent: &mut ChildSpawnerCommands<'_>, window: UnsavedIn, choice: UnsavedChoice, label: &str) {
    parent
        .spawn((
            Button,
            window,
            choice,
            if choice == UnsavedChoice::Save { ThemedButton::Cta } else { ThemedButton::Tool },
            Node {
                height: Val::Px(36.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(ROW_BG),
            BorderColor::all(STEEL_EDGE),
            FocusPolicy::Block,
        ))
        .with_child((
            Text::new(label),
            TextFont { font_size: FontSize::Px(14.0), ..default() },
            TextColor(PAPER),
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
}

/// What a window's own system needs to ask and to hear the answer. Its other queries keep out
/// of the way with `Without<UnsavedIn>`.
#[allow(clippy::type_complexity)]
#[derive(SystemParam)]
pub(crate) struct UnsavedPrompt<'w, 's> {
    sheets: Query<'w, 's, (&'static UnsavedIn, &'static mut Node), With<UnsavedPromptRoot>>,
    presses: Query<'w, 's, (&'static UnsavedIn, &'static UnsavedChoice, &'static Interaction), Changed<Interaction>>,
    buttons: Query<
        'w,
        's,
        (
            &'static UnsavedIn,
            &'static UnsavedChoice,
            &'static Interaction,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
        ),
    >,
}

impl UnsavedPrompt<'_, '_> {
    /// The answer clicked in `window` this frame.
    pub(crate) fn answer(&self, window: UnsavedIn) -> Option<UnsavedChoice> {
        let mut pressed = self.presses.iter().filter(|(of, _, i)| **of == window && **i == Interaction::Pressed);
        pressed.next().map(|(_, choice, _)| *choice)
    }

    /// Show the question of `window` while `asking`.
    pub(crate) fn show(&mut self, window: UnsavedIn, asking: bool) {
        for (_, mut node) in self.sheets.iter_mut().filter(|(of, _)| **of == window) {
            let display = if asking { Display::Flex } else { Display::None };
            if node.display != display {
                node.display = display;
            }
        }
        for (_, choice, interaction, mut fill, mut edge) in self.buttons.iter_mut().filter(|(of, ..)| **of == window) {
            let (body, line) = if *choice == UnsavedChoice::Save { (GO, GO_EDGE) } else { (ROW_BG, STEEL_EDGE) };
            let (body, line) = button_hover_style(body, line, *interaction);
            fill.set_if_neq(BackgroundColor(body));
            edge.set_if_neq(BorderColor::all(line));
        }
    }
}
