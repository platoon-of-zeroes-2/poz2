//! The five seconds between the host's Start and the match ([`poz2_net::START_COUNTDOWN_MS`]).
//!
//! A bar over the lobby, the menu and every sheet counts them down for everybody, with a
//! button to call the start off. The big Start button does the same while the bar is there.
//! Afterwards the bar says for a moment who it was.
//!
//! The countdown itself is the host's or the server's; nothing here starts a match.

use std::time::{Duration, Instant};

use super::widgets::{button, set_text, text};
use super::*;
use crate::SessionPeerBridge;
use crate::audio::GameSfx;
use crate::chat_ping::ChatState;
use crate::ui_button::Interaction;
use crate::ui_chrome::NoChrome;

/// Over every sheet of the lobby and the Options window, under the loading screen.
const BAR_Z: i32 = 239;
const _: () = assert!(BAR_Z > crate::asset_packer_ui::PACKER_Z);
/// How long the bar says why the start is off.
const NOTICE: Duration = Duration::from_secs(4);
/// The second press of a double click on Start does not take the start back.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// What a call-off starts with, from the host and from a session server.
const CALLED_OFF: &str = "Start cancelled";
pub(super) const CANCEL_LABEL: &str = "CANCEL START";
pub(crate) const CANCEL_BG: Color = Color::srgb(0.46, 0.13, 0.10);

#[derive(Component)]
pub(crate) struct CountdownBar;

#[derive(Component)]
pub(crate) struct CountdownLine;

#[derive(Component)]
pub(crate) struct CancelStartButton;

/// What is left before the match of the LAN or P2P lobby this player is in.
pub(super) fn lan_countdown(state: &LobbyState) -> Option<u32> {
    let there = match &state.net {
        NetMode::Offline => false,
        NetMode::Host(_) => true,
        NetMode::Client { client, .. } => client.is_connected(),
    };
    state.lobby.launch_countdown_ms.filter(|_| there && state.pending_launch.is_none())
}

/// The session whose players still gather.
fn waiting_session(bridge: &SessionPeerBridge) -> Option<&poz2_net::SessionLobby> {
    let waiting = bridge.is_attached() && !bridge.world_ready && !bridge.awaiting_launch;
    bridge.lobby.as_ref().filter(|session| waiting && session.phase.hides_enemy_loadouts())
}

/// Call the start off in a LAN or P2P lobby.
pub(super) fn cancel_lan_start(state: &mut LobbyState) {
    match &state.net {
        NetMode::Offline => {}
        NetMode::Host(host) => {
            if let Some(seat) = seats::own_seat_id(state) {
                host.cancel_start(seat);
            }
        }
        NetMode::Client { client, .. } => {
            if let Err(err) = client.send(ClientMsg::CancelStart) {
                state.status_text = format!("The start was not cancelled: {err:#}");
            }
        }
    }
}

pub(super) fn is_double_click(pressed_at: Option<Instant>) -> bool {
    pressed_at.is_some_and(|at| at.elapsed() < DOUBLE_CLICK)
}

fn headline(left_ms: u32) -> String {
    format!("STARTING IN {}\u{2026}", left_ms.div_ceil(1000))
}

pub(crate) fn spawn_countdown_bar(mut commands: Commands) {
    commands
        .spawn((
            CountdownBar,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(12.0),
                width: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                ..default()
            },
            FocusPolicy::Pass,
            Pickable::IGNORE,
            GlobalZIndex(BAR_Z),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    height: Val::Px(76.0),
                    max_width: Val::Percent(94.0),
                    padding: UiRect::axes(Val::Px(26.0), Val::Px(10.0)),
                    border: UiRect::all(Val::Px(3.0)),
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(26.0),
                    ..default()
                },
                NoChrome,
                BackgroundColor(GUNMETAL_DEEP),
                BorderColor::all(GO_EDGE),
                FocusPolicy::Block,
            ))
            .with_children(|bar| {
                text(bar, "", 30.0, GO_EDGE, None, CountdownLine);
                button(bar, CancelStartButton, CANCEL_LABEL, (), Val::Px(220.0), 50.0, 19.0, CANCEL_BG, GO_EDGE);
            });
        });
}

pub(crate) fn handle_countdown_button(
    clicks: Query<&Interaction, (With<CancelStartButton>, Changed<Interaction>)>,
    mut lobby: ResMut<LobbyState>,
    bridge: Res<SessionPeerBridge>,
) {
    if !clicks.iter().any(|interaction| *interaction == Interaction::Pressed) {
        return;
    }
    if waiting_session(&bridge).is_some_and(|session| session.launch_countdown_ms.is_some()) {
        if let Some(peer) = &bridge.peer {
            let _ = peer.lock().unwrap_or_else(|poison| poison.into_inner()).send(poz2_net::NetMsg::CancelStart);
        }
    } else if lan_countdown(&lobby).is_some() {
        cancel_lan_start(&mut lobby);
    }
}

/// Why the last start was called off, as the host or the server put it.
fn call_off_line(lobby: &LobbyState, chat: &ChatState, session: bool) -> Option<String> {
    if !session {
        return lobby.status_text.starts_with(CALLED_OFF).then(|| lobby.status_text.clone());
    }
    // The bridge writes the server's words into the chat, with who said them before.
    let mut told = chat.messages.iter().rev().filter(|entry| matches!(entry.sender.as_str(), "" | "SYSTEM"));
    told.find_map(|entry| entry.text.find(CALLED_OFF).map(|at| entry.text[at..].to_string()))
}

#[derive(Default)]
pub(crate) struct Told {
    /// The second shown last.
    left_ms: Option<u32>,
    notice_until: Option<Instant>,
}

/// Show the countdown, sound a rising pip for every second of it, and say who ended it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_countdown_bar(
    lobby: Res<LobbyState>,
    bridge: Res<SessionPeerBridge>,
    chat: Res<ChatState>,
    mut told: Local<Told>,
    mut bars: Query<&mut Node, (With<CountdownBar>, Without<CancelStartButton>)>,
    mut buttons: Query<(&Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor), With<CancelStartButton>>,
    mut lines: Query<&mut Text, With<CountdownLine>>,
    mut sfx: MessageWriter<GameSfx>,
) {
    let session = waiting_session(&bridge).filter(|_| lobby.open);
    let left_ms = match session {
        Some(session) => session.launch_countdown_ms,
        None => lan_countdown(&lobby).filter(|_| lobby.open),
    };
    if told.left_ms != left_ms {
        // Not when the match has begun, nor when the player has left.
        let still_here = lobby.open
            && lobby.pending_launch.is_none()
            && !bridge.awaiting_launch
            && (session.is_some() || !matches!(lobby.net, NetMode::Offline));
        told.notice_until = (left_ms.is_none() && still_here).then(|| Instant::now() + NOTICE);
        told.left_ms = left_ms;
        if let Some(left_ms) = left_ms {
            sfx.write(GameSfx::CountdownTick(left_ms.div_ceil(1000).min(255) as u8));
        }
    }
    let line = match left_ms {
        Some(left_ms) => Some(headline(left_ms)),
        None if lobby.open && told.notice_until.is_some_and(|until| Instant::now() < until) => {
            Some(call_off_line(&lobby, &chat, session.is_some()).unwrap_or_else(|| format!("{CALLED_OFF}.")))
        }
        None => None,
    };
    for mut node in &mut bars {
        set_display(&mut node, line.is_some());
    }
    // Who only watches has no say.
    let plays = session.is_none()
        || bridge.peer.as_ref().is_some_and(|p| p.lock().unwrap_or_else(|poison| poison.into_inner()).player_id().is_some());
    for (interaction, mut node, mut bg, mut edge) in &mut buttons {
        set_display(&mut node, left_ms.is_some() && plays);
        let (fill, border) = button_hover_style(CANCEL_BG, GO_EDGE, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    if let Some(line) = line {
        for mut label in &mut lines {
            set_text(&mut label, line.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_button::Interaction;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, with};

    /// A 1v1 hosted here with its second seat open, and somebody in it.
    fn host_and_guest() -> (LobbyState, LobbyState) {
        let mut host = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        host.host_bind_addr = "127.0.0.1:0".into();
        host.lobby.slots[1].controller = SlotController::Empty;
        host_match(&mut host);
        let NetMode::Host(net) = &host.net else { panic!("{}", host.status_text) };
        let mut guest = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        guest.join_addr = net.local_addr().unwrap().to_string();
        guest.player_name = "Bob".into();
        join_match(&mut guest, None);
        both(&mut host, &mut guest, "a seat", |host, guest| {
            seats::own_seat_id(guest).is_some() && seats::line_up_problem(host).is_none() && humans(host) == 2
        });
        (host, guest)
    }

    fn humans(state: &LobbyState) -> usize {
        state.lobby.slots.iter().filter(|s| matches!(s.controller, SlotController::Human { connected: true, .. })).count()
    }

    #[track_caller]
    fn both(host: &mut LobbyState, guest: &mut LobbyState, what: &str, done: impl Fn(&LobbyState, &LobbyState) -> bool) {
        let start = Instant::now();
        while !done(host, guest) {
            assert!(start.elapsed() < Duration::from_secs(15), "no {what}: {} / {}", host.status_text, guest.status_text);
            poll_network(host);
            poll_network(guest);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn counting(host: &LobbyState, guest: &LobbyState) -> bool {
        lan_countdown(host).is_some() && lan_countdown(guest).is_some()
    }

    fn start_label(state: &LobbyState) -> String {
        role_text(state, &[], LobbyTextRole::Start).0
    }

    #[test]
    fn everybodys_start_button_is_the_way_out_of_the_countdown() {
        let (mut host, mut guest) = host_and_guest();
        assert_eq!((start_label(&host).as_str(), start_label(&guest).as_str()), ("START MATCH", "Ready Up"));
        apply_button(&mut host, LobbyButton::Start);
        assert!(host.pending_launch.is_none(), "nobody is thrown into a match at once");
        apply_button(&mut host, LobbyButton::Start);
        assert!(lan_countdown(&host).is_some(), "a double click is one start");
        both(&mut host, &mut guest, "countdown", counting);
        for state in [&host, &guest] {
            assert_eq!(start_label(state), CANCEL_LABEL);
            assert_eq!(button_style(state, &[], LobbyButton::Start), (CANCEL_BG, GO_EDGE, true));
        }

        apply_button(&mut guest, LobbyButton::Start);
        both(&mut host, &mut guest, "end", |h, g| lan_countdown(h).is_none() && lan_countdown(g).is_none());
        for state in [&host, &guest] {
            assert_eq!(state.status_text, "Start cancelled by Bob.");
            assert!(state.pending_launch.is_none());
        }
        assert_eq!((start_label(&host).as_str(), start_label(&guest).as_str()), ("START MATCH", "Ready Up"));

        // The host's own change of mind.
        apply_button(&mut host, LobbyButton::Start);
        both(&mut host, &mut guest, "second countdown", counting);
        host.start_pressed_at = None;
        apply_button(&mut host, LobbyButton::Start);
        both(&mut host, &mut guest, "second end", |h, g| lan_countdown(h).is_none() && lan_countdown(g).is_none());
        assert!(guest.status_text.starts_with("Start cancelled by "), "{}", guest.status_text);
    }

    #[test]
    fn the_match_starts_for_everybody_when_the_countdown_is_over() {
        let (mut host, mut guest) = host_and_guest();
        let NetMode::Host(net) = &host.net else { unreachable!() };
        net.set_start_countdown_ms(300);
        apply_button(&mut host, LobbyButton::Start);
        assert!(host.pending_launch.is_none());
        both(&mut host, &mut guest, "match", |h, g| h.pending_launch.is_some() && g.pending_launch.is_some());
        let lobby = |state: &LobbyState| state.pending_launch.as_ref().unwrap().lobby.clone();
        assert_eq!(lobby(&host).seed, lobby(&guest).seed);
        assert!(lobby(&host).started && lobby(&host).launch_countdown_ms.is_none());
        assert_eq!((lan_countdown(&host), lan_countdown(&guest)), (None, None));
    }

    #[test]
    fn a_skirmish_against_the_ai_starts_at_once_hosted_or_not() {
        for hosted in [false, true] {
            let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
            state.host_bind_addr = "127.0.0.1:0".into();
            state.lobby.slots[1].controller = SlotController::TacticalAi;
            if hosted {
                host_match(&mut state);
                assert!(matches!(state.net, NetMode::Host(_)), "{}", state.status_text);
            }
            apply_button(&mut state, LobbyButton::Start);
            assert!(state.pending_launch.is_some(), "hosted {hosted}: {}", state.status_text);
            assert_eq!(lan_countdown(&state), None);
        }
    }

    /// The lobby of `state` with the bar over it.
    fn bar_app(state: LobbyState, w: f32, h: f32) -> App {
        let mut app = lobby_app(w, h);
        app.insert_resource(state)
            .init_resource::<SessionPeerBridge>()
            .init_resource::<ChatState>()
            .add_message::<GameSfx>()
            .add_systems(Startup, spawn_countdown_bar)
            .add_systems(
                Update,
                (handle_countdown_button, sync_countdown_bar).chain().after(handle_lobby_ui_and_network),
            );
        // The lobby app has run its Startup schedule already.
        app.world_mut().run_schedule(Startup);
        (0..4).for_each(|_| app.update());
        app
    }

    fn line(app: &mut App) -> Option<String> {
        let line = with::<CountdownLine>(app)[0];
        rect_of(app.world(), line).map(|_| app.world().get::<Text>(line).unwrap().0.clone())
    }

    fn cancel_rect(app: &mut App) -> Option<Rect> {
        let button = with::<CancelStartButton>(app)[0];
        rect_of(app.world(), button)
    }

    #[track_caller]
    fn update_until(app: &mut App, mut done: impl FnMut(&mut App) -> bool) {
        let start = Instant::now();
        while !done(app) {
            assert!(start.elapsed() < Duration::from_secs(15), "timed out: {:?}", line(app));
            app.update();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Host and guest both have the bar, at every window size, clear of the Start button; it
    /// ticks once a second, and its button works.
    #[test]
    fn the_bar_counts_ticks_and_cancels_for_host_and_guest() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
            let (host, guest) = host_and_guest();
            let (mut host, mut guest) = (bar_app(host, w, h), bar_app(guest, w, h));
            assert_eq!((line(&mut host), line(&mut guest)), (None, None), "{w}x{h}: nothing to say");
            apply_button(&mut host.world_mut().resource_mut::<LobbyState>(), LobbyButton::Start);
            for app in [&mut host, &mut guest] {
                update_until(app, |app| line(app).is_some());
                (0..4).for_each(|_| app.update());
                let shown = line(app).unwrap();
                assert!(shown.starts_with("STARTING IN ") && shown.ends_with('\u{2026}'), "{shown}");
                assert_eq!(app.world().resource::<Messages<GameSfx>>().iter_current_update_messages().count(), 0, "one tick a second");
                let k = 1.0 / app.world().resource::<UiScale>().0;
                let screen = Rect::new(0.0, 0.0, w * k, h * k);
                let cancel = cancel_rect(app).expect("everybody may cancel");
                assert!(screen.contains(cancel.min) && screen.contains(cancel.max), "{w}x{h}: {cancel:?}");
                let start = with::<LobbyButton>(app)
                    .into_iter()
                    .find(|e| app.world().get::<LobbyButton>(*e) == Some(&LobbyButton::Start))
                    .and_then(|e| rect_of(app.world(), e))
                    .expect("the Start button");
                assert!(!overlap(cancel, start), "{w}x{h}");
                assert_eq!(cut_texts(app), Vec::<String>::new(), "{w}x{h}");
                assert_eq!(flat_boxes(app), Vec::<String>::new(), "{w}x{h}");
            }
            // The guest presses the bar's own button. Not a whole frame: without a cursor over
            // it, Bevy's focus pass lifts the press.
            let button = with::<CancelStartButton>(&mut guest)[0];
            guest.world_mut().entity_mut(button).insert(Interaction::Pressed);
            guest.world_mut().run_schedule(Update);
            guest.world_mut().entity_mut(button).insert(Interaction::None);
            for app in [&mut host, &mut guest] {
                update_until(app, |app| line(app).as_deref() == Some("Start cancelled by Bob."));
                (0..4).for_each(|_| app.update());
                assert_eq!(cancel_rect(app), None, "{w}x{h}: nothing left to cancel");
            }
        }
    }

    #[test]
    fn every_second_ticks_once() {
        let (mut host, _guest) = host_and_guest();
        host.lobby.launch_countdown_ms = Some(5000);
        let mut world = World::new();
        world.insert_resource(host);
        world.init_resource::<SessionPeerBridge>();
        world.init_resource::<ChatState>();
        world.init_resource::<Messages<GameSfx>>();
        let mut schedule = Schedule::default();
        schedule.add_systems(sync_countdown_bar);
        let mut ticks = Vec::new();
        for left in [Some(5000), Some(5000), Some(4000), Some(4000), Some(3000), None, None] {
            world.resource_mut::<LobbyState>().lobby.launch_countdown_ms = left;
            schedule.run(&mut world);
            ticks.push(world.resource_mut::<Messages<GameSfx>>().drain().collect::<Vec<_>>());
        }
        let left: Vec<Option<u8>> = ticks
            .iter()
            .map(|heard| match heard[..] {
                [] => None,
                [GameSfx::CountdownTick(left)] => Some(left),
                _ => panic!("another sound than the count's: {heard:?}"),
            })
            .collect();
        assert_eq!(left, [Some(5), None, Some(4), None, Some(3), None, None]);
    }
}
