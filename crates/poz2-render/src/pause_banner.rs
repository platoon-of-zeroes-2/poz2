//! The big **PAUSED** banner: why nothing on the battlefield moves, and how to go on.
//!
//! It stands over the upper middle of the screen, so orders can still be given below it where
//! the match allows them while paused. The Esc menu has a Resume button of its own, and a match
//! that waits for somebody's resync says so in its own window ([`crate::desync_recovery`]).

use bevy::prelude::*;
use bevy::ui::FocusPolicy;

use crate::desync_recovery::MatchSync;
use crate::gui::MatchVoteHud;
use crate::input::PlayerControlState;
use crate::keybinds::{KeyAction, KeybindConfig};
use crate::lobby::widgets::{button, text};
use crate::lobby::{LobbyState, ReplayPlaybackState};
use crate::ui_chrome::NoChrome;
use crate::ui_button::Interaction;
use crate::{PauseMenuState, SimResource};

/// Over the HUD, under the Esc menu (215).
const BANNER_Z: i32 = 212;

const GOLD: Color = Color::srgb(1.0, 0.86, 0.38);
const RESUME_BG: Color = Color::srgba(0.16, 0.38, 0.18, 0.98);
const RESUME_EDGE: Color = Color::srgb(0.52, 0.88, 0.46);

#[derive(Component)]
pub(crate) struct PauseBanner;

#[derive(Component)]
pub(crate) struct PauseHint;

#[derive(Component)]
pub(crate) struct ResumeButton;

/// The line under PAUSED, or `None` while the banner is hidden.
pub(crate) fn pause_hint(paused: bool, covered: bool, hud: &MatchVoteHud, key: &str) -> Option<String> {
    let paused = if hud.online { hud.net_paused } else { paused };
    if !paused || covered {
        return None;
    }
    Some(if hud.online {
        format!("Press {key} or click Resume to vote for going on (half of each team)")
    } else {
        format!("Units do not move. Press {key} or click Resume to go on")
    })
}

pub(crate) fn spawn_pause_banner(mut commands: Commands) {
    commands
        .spawn((
            PauseBanner,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(20.0),
                width: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                ..default()
            },
            // The field to its left and right takes clicks as ever.
            FocusPolicy::Pass,
            Pickable::IGNORE,
            ZIndex(BANNER_Z),
            GlobalZIndex(BANNER_Z),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(8.0),
                    padding: UiRect::axes(Val::Px(44.0), Val::Px(14.0)),
                    border: UiRect::all(Val::Px(3.0)),
                    ..default()
                },
                NoChrome,
                BackgroundColor(Color::srgba(0.04, 0.05, 0.07, 0.90)),
                BorderColor::all(GOLD),
                FocusPolicy::Block,
            ))
            .with_children(|panel| {
                text(panel, "PAUSED", 58.0, GOLD, None, ());
                text(panel, "", 16.0, Color::srgb(0.94, 0.94, 0.91), None, PauseHint);
                button(panel, ResumeButton, "Resume", (), Val::Px(190.0), 42.0, 19.0, RESUME_BG, RESUME_EDGE);
            });
        });
}

/// Show the banner while the match is paused, and resume at a click.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_pause_banner(
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    menu: Res<PauseMenuState>,
    lobby: Res<LobbyState>,
    replay: Option<Res<ReplayPlaybackState>>,
    hud: Option<Res<MatchVoteHud>>,
    sync: Option<Res<MatchSync>>,
    keys: Option<Res<KeybindConfig>>,
    mut banners: Query<&mut Node, With<PauseBanner>>,
    mut hints: Query<&mut Text, With<PauseHint>>,
    mut buttons: Query<(Ref<Interaction>, &mut BackgroundColor), With<ResumeButton>>,
) {
    let covered = menu.open
        || lobby.open
        || replay.is_some_and(|r| r.active)
        || sync.is_some_and(|s| s.is_open())
        || sim.world.winner_team.is_some();
    let offline = MatchVoteHud::default();
    let key = keys.map_or_else(|| "Pause".to_string(), |k| k.label(KeyAction::PauseGame));
    let hint = pause_hint(sim.paused, covered, hud.as_deref().unwrap_or(&offline), &key);
    for mut node in &mut banners {
        let display = if hint.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    let Some(hint) = hint else { return };
    for mut line in &mut hints {
        if line.0 != hint {
            line.0.clone_from(&hint);
        }
    }
    for (interaction, mut bg) in &mut buttons {
        if *interaction != Interaction::None {
            ctrl.ui_pointer_busy = true;
        }
        if interaction.is_changed() && *interaction == Interaction::Pressed {
            // On a server this is the wish to go on; its answer decides (`drive_session_peer`).
            sim.paused = false;
        }
        let fill = match *interaction {
            Interaction::Pressed => RESUME_BG.lighter(0.16),
            Interaction::Hovered => RESUME_BG.lighter(0.08),
            Interaction::None => RESUME_BG,
        };
        bg.set_if_neq(BackgroundColor(fill));
    }
}

#[cfg(test)]
mod tests {
    use crate::ui_button::Interaction;
    use super::*;

    #[test]
    fn a_paused_match_says_so_and_one_click_goes_on() {
        let offline = MatchVoteHud::default();
        assert_eq!(pause_hint(false, false, &offline, "Pause"), None);
        assert_eq!(pause_hint(true, true, &offline, "Pause"), None, "the Esc menu or a resync covers it");
        assert!(pause_hint(true, false, &offline, "F9").unwrap().contains("Press F9 or click Resume"));
        let held = MatchVoteHud { online: true, net_paused: true, pause_vote: None };
        assert!(pause_hint(false, false, &held, "Pause").unwrap().contains("vote"));

        let mut app = App::new();
        let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(crate::m20_replay_tests::flat_world(96));
        sim.paused = true;
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.open = false;
        app.insert_resource(sim)
            .insert_resource(lobby)
            .init_resource::<PlayerControlState>()
            .init_resource::<PauseMenuState>()
            .init_resource::<MatchSync>()
            .add_systems(Startup, spawn_pause_banner)
            .add_systems(Update, sync_pause_banner);
        app.update();
        let shown = |app: &mut App| {
            let mut banner = app.world_mut().query_filtered::<&Node, With<PauseBanner>>();
            banner.single(app.world()).unwrap().display == Display::Flex
        };
        assert!(shown(&mut app));
        app.world_mut().resource_mut::<MatchSync>().line_lost(None, crate::desync_recovery::Part::Guest);
        app.update();
        assert!(!shown(&mut app), "the window of the broken line covers it");
        *app.world_mut().resource_mut::<MatchSync>() = MatchSync::default();
        let mut button = app.world_mut().query_filtered::<Entity, With<ResumeButton>>();
        let button = button.single(app.world()).unwrap();
        app.world_mut().entity_mut(button).insert(Interaction::Pressed);
        app.update();
        app.update();
        assert!(!app.world().resource::<SimResource>().paused && !shown(&mut app));
    }
}
