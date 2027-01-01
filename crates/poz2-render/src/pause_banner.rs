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
use crate::lobby::{GO, GO_EDGE, GOLD, LobbyState, PAPER, ReplayPlaybackState, button_hover_style};
use crate::player_loadouts_tab::LoadoutsTab;
use crate::ui_button::Interaction;
use crate::ui_theme::{DarkGround, Face, HudWindow, Skin, ThemedButton, sheet};
use crate::{PauseMenuState, SimResource};

/// Over the HUD (60 at most), under whatever a player opens to read while the match stands:
/// Players & Loadouts (120), the commander's card (205) and the Esc menu (215).
pub(crate) const BANNER_Z: i32 = 100;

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
        format!("Press {key} or click Resume to vote for going on (half of each team).")
    } else {
        format!("Units do not move. Press {key} or click Resume to go on.")
    })
}

pub(crate) fn spawn_pause_banner(mut commands: Commands) {
    commands
        .spawn((
            PauseBanner,
            HudWindow,
            crate::ui_clicks::ClicksLikeAWindow,
            DarkGround,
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
            let node = Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(8.0),
                padding: UiRect::axes(Val::Px(44.0), Val::Px(18.0)),
                ..default()
            };
            sheet(root, Skin::Room, node, FocusPolicy::Block, |panel| {
                text(panel, "PAUSED", 58.0, GOLD, None, ());
                text(panel, "", 16.0, PAPER, None, (PauseHint, Face::Body));
                button(panel, (ResumeButton, ThemedButton::Cta), "Resume", (), Val::Px(190.0), 42.0, 21.0, GO, GO_EDGE);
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
    (sync, players): (Option<Res<MatchSync>>, Option<Res<LoadoutsTab>>),
    keys: Option<Res<KeybindConfig>>,
    mut banners: Query<&mut Node, With<PauseBanner>>,
    mut hints: Query<&mut Text, With<PauseHint>>,
    mut buttons: Query<(Ref<Interaction>, &mut BackgroundColor), With<ResumeButton>>,
) {
    let covered = menu.open
        || lobby.open
        || replay.is_some_and(|r| r.active)
        || sync.is_some_and(|s| s.is_open())
        // It lies across the banner and would leave the upper half of it.
        || players.is_some_and(|tab| tab.open)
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
        // Only at a change: in between, the theme has painted over it.
        if interaction.is_changed() {
            bg.0 = button_hover_style(GO, GO_EDGE, *interaction).0;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::ui_button::Interaction;
    use super::*;

    /// The banner lay over the commander's card and over Players & Loadouts, which players open
    /// in a pause of all times.
    #[test]
    fn what_is_opened_in_a_pause_lies_over_the_banner() {
        for (what, z) in [
            ("Players & Loadouts", crate::player_loadouts_tab::LOADOUTS_Z),
            ("the commander's card", crate::gui::COMMANDER_PREVIEW_Z),
        ] {
            assert!(BANNER_Z < z, "{what} at {z}");
        }
        assert!(BANNER_Z > 60, "over the HUD");
        let mut app = App::new();
        app.add_systems(Startup, spawn_pause_banner);
        app.update();
        let mut banner = app.world_mut().query_filtered::<&GlobalZIndex, (With<PauseBanner>, With<crate::ui_clicks::ClicksLikeAWindow>)>();
        assert_eq!(banner.single(app.world()).unwrap().0, BANNER_Z);
    }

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
            .init_resource::<LoadoutsTab>()
            .add_systems(Startup, spawn_pause_banner)
            .add_systems(Update, sync_pause_banner);
        app.update();
        let shown = |app: &mut App| {
            let mut banner = app.world_mut().query_filtered::<&Node, With<PauseBanner>>();
            banner.single(app.world()).unwrap().display == Display::Flex
        };
        assert!(shown(&mut app));
        app.world_mut().resource_mut::<LoadoutsTab>().open = true;
        app.update();
        assert!(!shown(&mut app), "Players & Loadouts would cut it in half");
        app.world_mut().resource_mut::<LoadoutsTab>().open = false;
        app.update();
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
