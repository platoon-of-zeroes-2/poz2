//! Leaving a match somebody was matched for costs something, so the player is asked first.
//!
//! [`leave_risk`] knows what is at stake, [`ask_before_leaving`] stands in front of every way
//! out, and the dialog says it in plain words. Whoever stays has lost nothing: the dialog also
//! goes away by itself once there is nothing left to leave.

use bevy::app::AppExit;
use bevy::ui::FocusPolicy;
use poz2_net::DODGE_ELO_PENALTY;

use super::online::OnlineState;
use super::widgets::{button, row, set_text, text};
use super::*;
use crate::SessionPeerBridge;
use crate::gui::PauseMenuState;
use crate::ui_button::Interaction;
use crate::player_cards::CARD_Z;

/// Over a player's card and the toast of the friends list.
const PROMPT_Z: i32 = CARD_Z + 2;
const PROMPT_W: f32 = 560.0;

/// What leaving now does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaveRisk {
    /// The room of a match that was found and has not begun. Against computers it is not rated.
    Room { rated: bool },
    /// A rated match that is being played.
    RankedMatch,
}

/// Where the player is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaveVia {
    /// Out of the room, to the main menu.
    Room,
    /// Out of the match, to the main menu.
    Match,
    Desktop,
}

/// The question on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LeavePrompt {
    pub risk: LeaveRisk,
    pub via: LeaveVia,
}

impl LeavePrompt {
    fn title(self) -> &'static str {
        match self.risk {
            LeaveRisk::Room { .. } => "LEAVE THE MATCH THAT WAS FOUND?",
            LeaveRisk::RankedMatch => "LEAVE A RANKED MATCH?",
        }
    }

    fn body(self) -> String {
        match self.risk {
            LeaveRisk::Room { rated: true } => format!(
                "You have been matched. Leaving now calls the match off for everybody, and you alone lose \
                 {DODGE_ELO_PENALTY:.0} Elo for it."
            ),
            LeaveRisk::Room { rated: false } => {
                "You have been matched. Leaving now calls the match off for everybody in it. It is played against the \
                 AI, so it costs no Elo."
                    .into()
            }
            LeaveRisk::RankedMatch => "The match goes on without you: the AI takes over your army, and the result \
                                       still counts. If your team loses, you lose Elo. While the match runs you can \
                                       come back with Rejoin Match on the main menu."
                .into(),
        }
    }

    fn confirm(self) -> &'static str {
        match self.via {
            LeaveVia::Room | LeaveVia::Match => "Leave Match",
            LeaveVia::Desktop => "Leave & Quit",
        }
    }
}

/// What leaving would do right now, `None` when nobody is let down by it: no match was found, it
/// is a custom one, it is over, or the player only watches.
pub(crate) fn leave_risk(
    lobby: Option<&LobbyState>,
    online: Option<&OnlineState>,
    bridge: Option<&SessionPeerBridge>,
) -> Option<LeaveRisk> {
    let bridge = bridge.filter(|bridge| bridge.is_attached());
    // First, as the lobby keeps the room's view while the match is played.
    if bridge.is_some_and(|bridge| bridge.world_ready) {
        return bridge.is_some_and(SessionPeerBridge::is_playing_ranked).then_some(LeaveRisk::RankedMatch);
    }
    // Nor is a match a room any more whose server has hung up.
    let lobby = lobby.filter(|lobby| lobby.open);
    if let Some(view) = lobby.and_then(|lobby| lobby.session_view.as_ref()) {
        let matched = view.session.is_automatch && view.me.is_some();
        let rated = view.session.seats.iter().all(|seat| seat.ai_difficulty.is_none());
        return matched.then_some(LeaveRisk::Room { rated });
    }
    // Found, and still on the way into its room.
    let joining = online.is_some_and(OnlineState::joining_found_match)
        && (lobby.is_some_and(|lobby| lobby.pending_server_session.is_some())
            || bridge.is_some_and(SessionPeerBridge::in_automatch_room));
    joining.then(|| LeaveRisk::Room { rated: online.is_some_and(|online| online.found_is_rated()) })
}

/// Ask first where something is at stake. Otherwise a room is left at once; the other ways out
/// are the caller's own (`true`: go on).
pub(crate) fn ask_before_leaving(lobby: &mut LobbyState, risk: Option<LeaveRisk>, via: LeaveVia) -> bool {
    if let Some(risk) = risk {
        lobby.leave_prompt = Some(LeavePrompt { risk, via });
        return false;
    }
    if via == LeaveVia::Room {
        session_view::leave(lobby);
    }
    true
}

#[derive(Component)]
pub(crate) struct LeavePromptRoot;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaveButton {
    Stay,
    Leave,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaveText {
    Title,
    Body,
    Confirm,
}

fn spawn_leave_prompt(mut commands: Commands) {
    commands
        .spawn((
            LeavePromptRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(MODAL_SCRIM),
            FocusPolicy::Block,
            GlobalZIndex(PROMPT_Z),
        ))
        .with_children(|scrim| {
            scrim
                .spawn((
                    Node {
                        width: Val::Px(PROMPT_W),
                        max_width: Val::Percent(94.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(14.0),
                        padding: UiRect::all(Val::Px(22.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    crate::ui_chrome::NoChrome,
                    BackgroundColor(GUNMETAL_PANEL),
                    BorderColor::all(BRASS),
                ))
                .with_children(|panel| {
                    text(panel, "", 20.0, MILITARY_BRASS, None, LeaveText::Title);
                    text(panel, "", 15.0, PAPER, None, LeaveText::Body);
                    panel.spawn(Node { justify_content: JustifyContent::FlexEnd, ..row(10.0) }).with_children(|r| {
                        button(r, LeaveButton::Leave, "", LeaveText::Confirm, Val::Px(170.0), 40.0, 15.0, AXIS, STEEL_EDGE);
                        button(r, LeaveButton::Stay, "Stay", (), Val::Px(170.0), 40.0, 15.0, GO, GO_EDGE);
                    });
                });
        });
}

/// Show the question, carry out the answer, and drop it once there is nothing left to leave.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn drive_leave_prompt(
    mut lobby: ResMut<LobbyState>,
    online: Option<Res<OnlineState>>,
    bridge: Option<Res<SessionPeerBridge>>,
    sim: Option<Res<crate::SimResource>>,
    mut pause_menu: Option<ResMut<PauseMenuState>>,
    mut exit: MessageWriter<AppExit>,
    clicks: Query<(&LeaveButton, &Interaction), Changed<Interaction>>,
    mut roots: Query<&mut Node, With<LeavePromptRoot>>,
    mut looks: Query<(&LeaveButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut lines: Query<(&LeaveText, &mut Text)>,
) {
    if let Some(prompt) = lobby.leave_prompt {
        let over = sim.is_some_and(|sim| sim.world.winner_team.is_some()) && prompt.risk == LeaveRisk::RankedMatch;
        let risk = leave_risk(Some(&lobby), online.as_deref(), bridge.as_deref()).filter(|_| !over);
        // The match began, was called off or ended while the player was thinking.
        if risk != Some(prompt.risk) {
            lobby.leave_prompt = None;
        }
    }
    let answer = clicks.iter().find(|(_, i)| **i == Interaction::Pressed).map(|(kind, _)| *kind);
    if let (Some(prompt), Some(answer)) = (lobby.leave_prompt, answer) {
        lobby.leave_prompt = None;
        match (answer, prompt.via) {
            (LeaveButton::Stay, _) => {}
            (LeaveButton::Leave, LeaveVia::Room) => session_view::leave(&mut lobby),
            (LeaveButton::Leave, LeaveVia::Match) => {
                if let Some(pause_menu) = pause_menu.as_deref_mut() {
                    pause_menu.quit_to_lobby_requested = true;
                }
            }
            (LeaveButton::Leave, LeaveVia::Desktop) => {
                exit.write(AppExit::Success);
            }
        }
    }
    for mut node in &mut roots {
        set_display(&mut node, lobby.leave_prompt.is_some());
    }
    let Some(prompt) = lobby.leave_prompt else { return };
    for (kind, interaction, mut bg, mut edge) in &mut looks {
        let (fill, border) = if *kind == LeaveButton::Stay { (GO, GO_EDGE) } else { (AXIS, STEEL_EDGE) };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    for (role, mut line) in &mut lines {
        let want = match role {
            LeaveText::Title => prompt.title().to_string(),
            LeaveText::Body => prompt.body(),
            LeaveText::Confirm => prompt.confirm().to_string(),
        };
        set_text(&mut line, want);
    }
}

pub(crate) struct LeavePromptPlugin;

impl Plugin for LeavePromptPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_leave_prompt).add_systems(
            Update,
            drive_leave_prompt
                .after(crate::main_menu::handle_menu_buttons)
                .after(crate::gui::handle_pause_menu)
                .before(fit_lobby_button_labels),
        );
    }
}

#[cfg(test)]
#[path = "leave_prompt_tests.rs"]
mod tests;
