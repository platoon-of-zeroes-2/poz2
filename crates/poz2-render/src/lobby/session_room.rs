//! What a `poz2-server` session and the lobby tell each other before the match: the loadout of
//! the local seat, and in words what happens next.
//!
//! - **Confidential loadouts.** The server withholds the other team's army, commanders and
//!   bulletins until the match locks ([`poz2_net::SessionLobby::viewed_from_team`]); those
//!   seats read "Hidden" in the lobby. Teammates see each other's picks and can coordinate.
//! - **Publishing.** [`publish_session_loadout`] keeps the seat's loadout on the server in
//!   step with the lobby's, so the loading screen can show it to everyone.
//! - **A borrowed seat.** A search may need another army than the player's skirmish setup
//!   has; [`field_army`] puts it on the local seat and the seat gets its own army back once
//!   nothing online needs it.
//! - **An automatch room.** The server drafted the map and seated both teams, so there is
//!   nothing to start: for thirty seconds the players see who they meet, talk, claim a start
//!   on the map ([`NetMsg::ClaimStartSpot`]) and press Ready.
//!
//! The lobby itself shows the session's seats and map ([`super::session_view`]).

use poz2_net::{NetMsg, SeatStatus, SessionLobby, SessionPhase, SessionSeat};

use super::*;
use crate::SessionPeerBridge;
use crate::chat_ping::{ChatState, entry_label};

/// Newest chat and server lines shown.
const NOTE_LINES: usize = 4;

// ---------------------------------------------------------------------------------------
// Loadouts
// ---------------------------------------------------------------------------------------

/// Play `code`'s army online: it takes the local seat, with the loadout saved for it.
pub(crate) fn field_army(state: &mut LobbyState, code: &str) {
    if !matches!(state.net, NetMode::Offline) || Faction::from_code(code).is_none() {
        return;
    }
    let idx = local_slot_index(state);
    let Some(seat) = state.lobby.slots.get_mut(idx) else { return };
    if Faction::from_code(&seat.faction_code) == Faction::from_code(code) {
        return;
    }
    let own = std::mem::replace(&mut seat.faction_code, code.to_string());
    state.army_before_online.get_or_insert(own);
    reconcile_loadout(state);
}

/// Give the local seat its skirmish army back.
fn restore_army(state: &mut LobbyState) {
    if !matches!(state.net, NetMode::Offline) {
        return;
    }
    let Some(code) = state.army_before_online.take() else { return };
    let idx = local_slot_index(state);
    if let Some(seat) = state.lobby.slots.get_mut(idx) {
        seat.faction_code = code;
    }
    reconcile_loadout(state);
}

/// What the active profile brings when it plays `code`.
fn army_loadout(state: &LobbyState, code: &str) -> FactionLoadout {
    let faction = Faction::from_code(code).unwrap_or(Faction::Soviet);
    saved_loadout_for(&state.profiles, faction).unwrap_or_else(|| FactionLoadout {
        commanders: faction.default_retail_commanders(),
        bulletins: default_retail_bulletins(faction),
    })
}

pub(super) fn army_commander_rows(state: &LobbyState, code: &str) -> Vec<&'static RetailCommander> {
    army_loadout(state, code).commanders.into_iter().filter_map(RetailCommander::by_server_id).collect()
}

pub(super) fn army_commanders(state: &LobbyState, code: &str) -> Vec<&'static str> {
    army_commander_rows(state, code).into_iter().map(|row| row.name).collect()
}

pub(super) fn army_bulletins(state: &LobbyState, code: &str) -> Vec<&'static RetailBulletin> {
    army_loadout(state, code).bulletins.into_iter().flatten().filter_map(RetailBulletin::by_server_id).collect()
}

/// A loadout as a seat publishes it: retail `server_id`s as text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PublishedLoadout {
    army: String,
    commanders: Vec<String>,
    bulletins: Vec<String>,
}

impl PublishedLoadout {
    fn local(state: &LobbyState) -> Self {
        Self {
            army: local_faction(state).code().to_string(),
            commanders: state.local_retail_commanders.iter().map(u32::to_string).collect(),
            bulletins: state.local_retail_bulletins.iter().flatten().map(u32::to_string).collect(),
        }
    }

    fn same_picks(&self, seat: &SessionSeat) -> bool {
        seat.commanders == self.commanders && seat.bulletins == self.bulletins
    }
}

/// The loadout last sent, for its session and team.
#[derive(Resource, Default)]
pub(crate) struct SessionRoom {
    sent: Option<(u64, u8, PublishedLoadout)>,
}

/// What the local seat does not show yet of the loadout in the lobby. When the server kept the
/// seat's army (an automatch has settled it) the lobby takes that army instead of asking again.
fn loadout_to_publish(state: &mut LobbyState, room: &mut SessionRoom) -> Option<NetMsg> {
    let seat_of = |state: &LobbyState| {
        let view = state.session_view.as_ref()?;
        Some((view.session.session_id, view.session.seat(view.me?)?.clone()))
    };
    let (session, seat) = seat_of(state)?;
    let refused = room.sent.as_ref().is_some_and(|(id, team, sent)| {
        (*id, *team) == (session, seat.team) && sent.same_picks(&seat) && sent.army != seat.faction_code
    });
    if refused {
        session_view::army_refused(state);
    }
    let want = PublishedLoadout::local(state);
    if want.same_picks(&seat) && want.army == seat.faction_code {
        return None;
    }
    let key = (session, seat.team, want.clone());
    if room.sent.as_ref() == Some(&key) {
        return None; // on its way
    }
    room.sent = Some(key);
    if want.army != seat.faction_code {
        session_view::army_sent(state, &want.army);
    }
    Some(NetMsg::SetLoadout {
        faction_code: Some(want.army),
        commanders: Some(want.commanders),
        bulletins: Some(want.bulletins),
    })
}

/// Keep the session seat's loadout in step with the lobby's, and hand the seat back its
/// skirmish army once nothing online needs it.
pub(crate) fn publish_session_loadout(
    mut lobby: ResMut<LobbyState>,
    mut room: ResMut<SessionRoom>,
    online: Res<online::OnlineState>,
    bridge: Res<SessionPeerBridge>,
) {
    let Some(peer) = bridge.peer.as_ref() else {
        room.sent = None;
        let idle = lobby.open
            && !online.automatch_open
            && !online.searching()
            && !lobby.loadout_open
            && lobby.pending_server_session.is_none()
            && lobby.pending_launch.is_none();
        if idle && lobby.army_before_online.is_some() {
            restore_army(&mut lobby);
        }
        return;
    };
    if let Some(msg) = loadout_to_publish(&mut lobby, &mut room) {
        let _ = peer.lock().unwrap_or_else(|poison| poison.into_inner()).send(msg);
    }
}

// ---------------------------------------------------------------------------------------
// What the lobby says about a session
// ---------------------------------------------------------------------------------------

pub(super) fn is_ready(session: &SessionLobby, me: Option<PlayerId>) -> bool {
    me.and_then(|me| session.seat(me)).is_some_and(|seat| seat.ready)
}

/// The banner over an automatch.
pub(super) fn countdown_line(session: &SessionLobby, me: Option<PlayerId>) -> String {
    let Some(left_ms) = session.automatch_countdown_ms else {
        return "WAITING FOR EVERYBODY TO JOIN".into();
    };
    let secs = left_ms.div_ceil(1000);
    let todo = match (is_ready(session, me), session.rules.team_start_pick) {
        (true, _) => "YOU ARE READY",
        (false, true) => "PICK YOUR SPAWN & CLICK READY",
        (false, false) => "CLICK READY",
    };
    format!("MATCH STARTS IN {:02}:{:02} \u{2014} {todo}", secs / 60, secs % 60)
}

/// What happens next in an automatch room, and what leaving it does.
fn automatch_status(session: &SessionLobby) -> String {
    let people = || session.seats.iter().filter(|s| s.ai_difficulty.is_none());
    let (ready, all) = (people().filter(|s| s.ready).count(), people().count());
    let vs_ai = session.seats.iter().any(|s| s.ai_difficulty.is_some());
    let cost = if vs_ai { "" } else { " and costs you Elo" };
    format!("{ready} of {all} ready. Leaving the room calls the match off for everybody{cost}.")
}

/// What happens next, told to the player who can make it happen.
pub(super) fn room_status(session: &SessionLobby, me: Option<PlayerId>) -> String {
    let open = session.seats.iter().filter(|s| s.status == SeatStatus::Open).count();
    let host = session.lobby_host.and_then(|id| session.seat(id)).map(|s| sanitize_display_name(&s.name));
    let hosting = me.is_some() && session.lobby_host == me;
    if session.is_automatch {
        return automatch_status(session);
    }
    if session.launch_countdown_ms.is_some() {
        return "The match is about to start. Any player can cancel.".into();
    }
    if session.phase == SessionPhase::Drafting {
        return "The draft is running: ready up on the draft board.".into();
    }
    match (hosting, open) {
        (true, 0) => "Every seat is taken: draft teams and the map, or start now.".into(),
        (true, n) => format!("Waiting for {n} more player(s). You can start once both teams have one."),
        (false, _) => format!("{} starts the match.", host.unwrap_or_else(|| "The host".into())),
    }
}

/// Enabled for the lobby host only, and only when the server would accept it.
pub(super) fn can_start(session: &SessionLobby, me: Option<PlayerId>) -> (bool, bool) {
    let host = me.is_some() && session.lobby_host == me && teams_open(session) && session.launch_countdown_ms.is_none();
    let full = session.seats.iter().all(|s| s.status != SeatStatus::Open);
    let both = (0..2).all(|team| session.occupied().any(|s| s.team == team));
    let legal = session.army_conflict().is_none();
    (host && full && session.team_size != poz2_net::TeamSize::OneVOne, host && both && legal)
}

/// Whether players still change teams: before the draft and the match, and not in an automatch.
pub(super) fn teams_open(session: &SessionLobby) -> bool {
    session.phase == SessionPhase::Lobby && !session.is_automatch
}

/// The newest chat and server lines: why a start was refused, who said what.
pub(super) fn recent_notes(chat: &ChatState) -> String {
    let from = chat.messages.len().saturating_sub(NOTE_LINES);
    let lines: Vec<String> = chat.messages[from..]
        .iter()
        .map(|entry| match entry.sender.as_str() {
            "" | "SYSTEM" => entry.text.clone(),
            _ => entry_label(entry).0,
        })
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::session_view::{SessionLine, leave, project, sync_session_panels, sync_session_view};
    use crate::main_menu::MainMenu;
    use crate::player_cards::PlayerCardRegistry;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, with};
    use poz2_net::{GamePeer, GameServer, PeerConfig, PrivateEloStore, SessionConfig, TeamSize};
    use std::time::{Duration, Instant};

    fn server(size: TeamSize) -> GameServer {
        let cfg = SessionConfig { team_size: size, tick_hz: 0, ..SessionConfig::default() };
        GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap()
    }

    fn join(server: &GameServer, name: &str) -> GamePeer {
        let cfg = PeerConfig { name: name.into(), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&server.local_addr().to_string(), cfg).unwrap();
        wait(|| {
            peer.poll();
            peer.player_id().is_some()
        });
        peer
    }

    #[track_caller]
    fn wait(mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The lobby app with the room's systems, connected to `server` as `name`.
    fn room_app(server: &GameServer, name: &str, w: f32, h: f32) -> App {
        let mut app = lobby_app(w, h);
        app.init_resource::<ChatState>().init_resource::<SessionRoom>().init_resource::<online::OnlineState>();
        app.insert_resource(MainMenu { shown: true });
        app.add_event::<crate::audio::GameSfx>();
        let mut bridge = SessionPeerBridge::default();
        bridge.attach(join(server, name));
        app.insert_resource(bridge);
        app.add_systems(Startup, start_countdown::spawn_countdown_bar);
        app.add_systems(
            Update,
            (
                pump,
                handle_m41_lobby_panels,
                start_countdown::handle_countdown_button,
                sync_session_view,
                publish_session_loadout,
                sync_session_panels,
                start_countdown::sync_countdown_bar,
                show_odds,
                crate::player_cards::sync_odds_bars,
                sync_start_warning,
                sync_lobby_sidebar_width,
            )
                .chain()
                .after(handle_lobby_ui_and_network)
                .before(fit_lobby_button_labels),
        );
        app.init_resource::<PlayerCardRegistry>();
        // The lobby app has run its Startup schedule already.
        app.world_mut().run_schedule(Startup);
        app
    }

    /// The part of `drive_session_peer` the room needs.
    fn pump(mut bridge: ResMut<SessionPeerBridge>, mut state: ResMut<LobbyState>, mut chat: ResMut<ChatState>) {
        let claim = state.take_start_claim();
        let news = bridge.peer.as_ref().map(|peer| {
            let mut peer = peer.lock().unwrap();
            if let Some(spot_index) = claim {
                peer.send(NetMsg::ClaimStartSpot { spot_index }).unwrap();
            }
            let events = peer.poll();
            for event in &events {
                if let poz2_net::PeerEvent::Net(NetMsg::Error { message }) = event {
                    chat.push_incoming("SYSTEM".into(), format!("Session host: {message}"), false);
                }
            }
            let mut picks = events.into_iter().filter_map(|event| match event {
                poz2_net::PeerEvent::Net(NetMsg::TeamStartPicks { picks, .. }) => Some(picks),
                _ => None,
            });
            (picks.next_back(), peer.lobby().cloned(), peer.player_id())
        });
        let Some((picks, lobby, me)) = news else { return };
        if let Some(picks) = picks {
            bridge.team_start_picks = picks;
        }
        if let Some(lobby) = lobby {
            bridge.set_lobby(lobby);
        }
        state.session_start_picks = bridge.session_start_picks(me, &state.catalog);
    }

    fn show_odds(bridge: Res<SessionPeerBridge>, mut cards: ResMut<PlayerCardRegistry>) {
        if let Some(session) = &bridge.lobby {
            cards.show_session(session);
        }
    }

    #[track_caller]
    fn update_until(app: &mut App, mut done: impl FnMut(&App) -> bool) {
        let start = Instant::now();
        while !done(app) {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            app.update();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    const LONG: &str = "Oberstleutnant Wolfgang Longname";

    /// A room of a matchmaker's match; each player has a rating.
    fn automatch(size: TeamSize, names: &[&str]) -> GameServer {
        let seat = |(i, name): (usize, &&str)| poz2_net::ReservedSeat {
            name: (*name).into(),
            team: (i % 2) as u8,
            faction_code: ["soviet", "german"][i % 2].into(),
            card: Some(poz2_net::PlayerCard {
                name: (*name).into(),
                verified: true,
                country_code: Some("US".into()),
                party_tag: Some(1),
                mode_elo: 1500.0 + 10.0 * i as f64,
                rank: 14,
                ..Default::default()
            }),
            ..Default::default()
        };
        let plan = poz2_net::AutomatchPlan {
            map: "8p_a_map_with_quite_a_long_name".into(),
            seats: names.iter().enumerate().map(seat).collect(),
            vs_ai: names.len() < size.seats(),
            ai_difficulty: 16,
            ..Default::default()
        };
        let cfg = SessionConfig {
            team_size: size,
            tick_hz: 0,
            rules: poz2_sim::MatchRules::default().with_team_pick(),
            automatch: Some(plan),
            ..SessionConfig::default()
        };
        GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap()
    }

    fn find<T: Component + PartialEq>(app: &mut App, want: T) -> Entity {
        with::<T>(app).into_iter().find(|e| app.world().get::<T>(*e) == Some(&want)).expect("spawned")
    }

    fn visible(app: &mut App, want: LobbyButton) -> bool {
        let button = find(app, want);
        rect_of(app.world(), button).is_some()
    }

    fn state(app: &App) -> &LobbyState {
        app.world().resource::<LobbyState>()
    }

    /// Not a whole frame: without a cursor over it, Bevy's focus pass lifts the press.
    fn press(app: &mut App, entity: Entity) {
        app.world_mut().entity_mut(entity).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        app.world_mut().entity_mut(entity).insert(Interaction::None);
    }

    fn text_of<T: Component + PartialEq>(app: &mut App, want: T) -> String {
        let found = find(app, want);
        app.world().get::<Text>(found).unwrap().0.clone()
    }

    /// Countdown, start pins, ready and team chat of an automatch, against a real session.
    #[test]
    fn an_automatch_room_counts_down_and_takes_a_start_and_a_ready() {
        let server = automatch(TeamSize::TwoVTwo, &["Ann", "Bob"]);
        let mut app = room_app(&server, "Ann", 1920.0, 1080.0);
        update_until(&mut app, |app| state(app).session_view.is_some() && state(app).session_start_picks.is_some());
        app.update();
        assert!(!app.world().resource::<MainMenu>().shown, "straight into the match lobby");
        assert!(app.world().resource::<ChatState>().allow_in_lobby, "Enter talks to the team here");
        let _bob = join(&server, "Bob");
        update_until(&mut app, |app| {
            let bridge = app.world().resource::<SessionPeerBridge>();
            bridge.lobby.as_ref().is_some_and(|l| l.automatch_countdown_ms.is_some() && l.occupied().count() == 4)
        });
        app.update();
        let line = text_of(&mut app, SessionLine::Countdown);
        assert!(line.starts_with("MATCH STARTS IN 00:"), "{line}");
        assert!(line.ends_with("PICK YOUR SPAWN & CLICK READY"), "{line}");
        // Team 1 has the even places, Team 2 the odd ones.
        assert_eq!(text_of(&mut app, LobbyTextRole::SeatLine(0)), "[P1] R14 \u{2605} [US]  \u{b7}  in the lobby");
        assert_eq!(text_of(&mut app, LobbyTextRole::SeatLine(2)), "AI level 16");
        assert!(text_of(&mut app, LobbyTextRole::Status).contains("0 of 2 ready"));
        // The matchmaker settled all of this.
        assert!(!visible(&mut app, LobbyButton::OpenMap) && !visible(&mut app, LobbyButton::SwapSides));
        for seat in 0..4 {
            assert!(!visible(&mut app, LobbyButton::Team(seat)), "seat {seat}");
        }
        apply_button(&mut app.world_mut().resource_mut::<LobbyState>(), LobbyButton::Faction(0));
        assert_eq!(state(&app).faction_picker_slot, None, "the army is the one queued for");

        // A click on a pin claims the start; another gives it back.
        let map_path = state(&app).selected_map_path.clone();
        app.world_mut().resource_mut::<LobbyState>().start_spots = Some(StartSpotLayout {
            map_path,
            sides: [vec![(-10.0, -10.0), (10.0, -10.0)], vec![(-10.0, 10.0), (10.0, 10.0)]],
            width: 40.0,
            height: 40.0,
            on_picture: [0.0, 0.0, 1.0, 1.0],
        });
        app.update();
        let pin = |app: &App| app.world().resource::<LobbyState>().start_pin(1);
        let second = find(&mut app, M41LobbyButton::StartSpot(1));
        assert_eq!(app.world().get::<Node>(second).unwrap().display, Display::Flex);
        assert_eq!(pin(&app), StartPin::Open);
        press(&mut app, second);
        update_until(&mut app, |app| pin(app) == StartPin::Mine);
        press(&mut app, second);
        update_until(&mut app, |app| pin(app) == StartPin::Open);

        let ready = find(&mut app, LobbyButton::Start);
        assert_eq!(text_of(&mut app, LobbyTextRole::Start), "READY");
        for want in [true, false, true] {
            press(&mut app, ready);
            update_until(&mut app, |_| server.lobby().seats[0].ready == want);
            for _ in 0..200 {
                app.update();
                if text_of(&mut app, SessionLine::Countdown).ends_with("YOU ARE READY") == want {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            app.update();
            assert_eq!(text_of(&mut app, SessionLine::Countdown).ends_with("YOU ARE READY"), want);
            assert_eq!(text_of(&mut app, LobbyTextRole::Start), if want { "NOT READY" } else { "READY" });
        }

        let button = find(&mut app, LobbyButton::LeaveRoom);
        press(&mut app, button);
        app.update();
        assert!(!app.world().resource::<ChatState>().allow_in_lobby, "the menu has its Enter back");
        assert!(!app.world().resource::<SessionPeerBridge>().is_attached());
        assert!(app.world().resource::<MainMenu>().shown && state(&app).session_view.is_none());
        assert_eq!(state(&app).selected_map_path, "maps/test.sgb", "the skirmish setup is as it was");
    }

    /// Two real clients on a real server: each publishes its loadout, neither can read the
    /// other's, and the match start gives both up.
    #[test]
    fn a_seat_publishes_its_loadout_and_the_enemy_stays_hidden_until_the_start() {
        let server = server(TeamSize::OneVOne);
        let mut app = room_app(&server, "Ann", 1920.0, 1080.0);
        let mut foe = join(&server, "Bob");
        let commanders: Vec<String> = Faction::Okw.default_retail_commanders().iter().map(u32::to_string).collect();
        foe.send(NetMsg::SetLoadout {
            faction_code: Some("west_german".into()),
            commanders: Some(commanders.clone()),
            bulletins: Some(vec!["7".into()]),
        })
        .unwrap();
        let mine: Vec<String> =
            app.world().resource::<LobbyState>().local_retail_commanders.iter().map(u32::to_string).collect();
        update_until(&mut app, |_| {
            let full = server.lobby();
            full.seats[0].commanders == mine && full.seats[1].commanders == commanders
        });
        wait(|| {
            foe.poll();
            foe.lobby().unwrap().occupied().count() == 2
        });
        assert!(foe.lobby().unwrap().seats[0].loadout_hidden(), "Bob cannot read Ann's picks");
        for _ in 0..5 {
            app.update();
        }
        // Bob's seat is Team 2's first.
        assert!(matches!(&state(&app).lobby.slots[1].controller, SlotController::Human { name, .. } if name == "Bob"));
        assert!(hidden_armies::army_hidden(state(&app), 1) && !hidden_armies::army_hidden(state(&app), 0));
        let shown: String = with::<Text>(&mut app)
            .into_iter()
            .filter(|e| rect_of(app.world(), *e).is_some())
            .map(|e| app.world().get::<Text>(e).unwrap().0.clone() + "\n")
            .collect();
        assert!(shown.contains(hidden_armies::HIDDEN_LABEL) && !shown.contains("OKW"), "{shown}");
        assert!(state(&app).lobby.slots[1].commanders.is_empty(), "nothing to read");
        assert_eq!(state(&app).lobby.slots[0].commanders.len(), 3, "the player's own picks");

        // Ann is the host: Start Match is lit, and the start unmasks the lobby.
        assert_eq!(text_of(&mut app, LobbyTextRole::Start), "START MATCH");
        let start = find(&mut app, LobbyButton::Start);
        press(&mut app, start);
        update_until(&mut app, |app| {
            let lobby = app.world().resource::<SessionPeerBridge>().lobby.as_ref().unwrap();
            lobby.phase == SessionPhase::InMatch && lobby.seats[1].commanders == commanders
        });
    }

    /// Who may watch: what the host chose before there was a room goes to the server with them,
    /// and the row of the rules changes it from then on. A guest reads it, and a server that is
    /// not known to understand the message never gets one.
    #[test]
    fn the_host_decides_who_may_watch() {
        use poz2_net::SpectatorPolicy::{self, Delayed2m, Disabled, Live};
        let server = server(TeamSize::OneVOne);
        let mut host = room_app(&server, "Ann", 1920.0, 1080.0);
        let mut guest = room_app(&server, "Bob", 1920.0, 1080.0);
        let press_row = |app: &mut App| {
            app.world_mut().resource_mut::<LobbyState>().apply_m41_button(M41LobbyButton::Spectating);
        };
        let row = |app: &App| state(app).m41_text(M41LobbyText::Spectating);
        assert_eq!(row(&host), "2m Delay (Default)");
        press_row(&mut host);
        assert_eq!(row(&host), "Live (0s Delay)", "set before the room is there");
        update_until(&mut host, |app| state(app).session_view.as_ref().is_some_and(|view| view.sets_rules()));
        assert_eq!(row(&host), "Set by the Server");
        press_row(&mut host);
        (0..5).for_each(|_| host.update());
        assert!(state(&host).status_text.contains("has not said"), "{}", state(&host).status_text);
        assert!(host.world().resource::<SessionPeerBridge>().is_attached());

        // The host's game has asked for the server's list by itself, and the list names the room,
        // with the build of its server.
        assert!(host.world().resource::<online::OnlineState>().is_browsing());
        let listing = poz2_net::MatchListing::from_lobby(&server.lobby(), "", "", 7777, poz2_net::MatchKind::Custom);
        for app in [&mut host, &mut guest] {
            app.world_mut().resource_mut::<online::OnlineState>().rows = vec![online::BrowserRow {
                server_name: String::new(),
                matchmaker: String::new(),
                ping_ms: 0,
                listing: listing.clone(),
            }];
        }
        let told = |app: &App, want: SpectatorPolicy| {
            let bridge = app.world().resource::<SessionPeerBridge>();
            bridge.peer.as_ref().unwrap().lock().unwrap().spectator_policy() == want
        };
        for (want, text) in [(Live, "Live (0s Delay)"), (Disabled, "Disabled (Private)"), (Delayed2m, "2m Delay (Default)")] {
            for app in [&mut host, &mut guest] {
                update_until(app, |app| told(app, want) && row(app) == text);
            }
            press_row(&mut guest);
            assert_eq!(state(&guest).status_text, "The host decides who may watch.");
            press_row(&mut host);
        }

        // The host leaves a private room to the guest: it stays private.
        for app in [&mut host, &mut guest] {
            update_until(app, |app| told(app, Live) && row(app) == "Live (0s Delay)");
        }
        press_row(&mut host);
        for app in [&mut host, &mut guest] {
            update_until(app, |app| told(app, Disabled));
        }
        host.world_mut().resource_mut::<SessionPeerBridge>().detach();
        update_until(&mut guest, |app| state(app).session_view.as_ref().is_some_and(|view| view.sets_rules()));
        (0..20).for_each(|_| {
            guest.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        });
        assert!(told(&guest, Disabled));
        assert_eq!(row(&guest), "Disabled (Private)");
    }

    /// The host's Start counts down in everybody's room, everybody has the button that calls it
    /// off, and everybody reads who pressed it.
    #[test]
    fn any_player_of_a_room_can_cancel_the_countdown() {
        use start_countdown::{CancelStartButton, CountdownLine};
        let server = server(TeamSize::TwoVTwo);
        let mut host = room_app(&server, "Ann", 1920.0, 1080.0);
        let mut guest = room_app(&server, "Bob", 1280.0, 720.0);
        let seconds = |app: &App| app.world().resource::<SessionPeerBridge>().lobby.as_ref().and_then(|l| l.launch_countdown_ms);
        let both = |host: &mut App, guest: &mut App, done: &dyn Fn(&App) -> bool| {
            update_until(host, |app| done(app));
            update_until(guest, |app| done(app));
            (0..4).for_each(|_| [&mut *host, &mut *guest].into_iter().for_each(App::update));
        };
        both(&mut host, &mut guest, &|app| {
            app.world().resource::<SessionPeerBridge>().lobby.as_ref().is_some_and(|l| l.occupied().count() == 2)
        });
        let label = |app: &mut App| text_of(app, LobbyTextRole::Start);
        let bar = |app: &mut App| {
            let (line, button) = (with::<CountdownLine>(app)[0], with::<CancelStartButton>(app)[0]);
            let shown = rect_of(app.world(), line).map(|_| app.world().get::<Text>(line).unwrap().0.clone());
            (shown, rect_of(app.world(), button).is_some())
        };
        assert_eq!((label(&mut host).as_str(), label(&mut guest).as_str()), ("START MATCH", "Waiting for Host"));
        assert_eq!(bar(&mut host), (None, false));

        for from_the_bar in [false, true] {
            let start = find(&mut host, LobbyButton::Start);
            press(&mut host, start);
            both(&mut host, &mut guest, &|app| seconds(app).is_some());
            for app in [&mut host, &mut guest] {
                let (line, button) = bar(app);
                assert!(line.is_some_and(|line| line.starts_with("STARTING IN ")) && button);
                assert_eq!(label(app), start_countdown::CANCEL_LABEL);
                assert!(text_of(app, LobbyTextRole::Status).contains("Any player can cancel"));
                assert_eq!(cut_texts(app), Vec::<String>::new());
            }
            let cancel = if from_the_bar {
                with::<CancelStartButton>(&mut guest)[0]
            } else {
                find(&mut guest, LobbyButton::Start)
            };
            press(&mut guest, cancel);
            both(&mut host, &mut guest, &|app| seconds(app).is_none());
            for app in [&mut host, &mut guest] {
                assert_eq!(bar(app), (Some("Start cancelled by Bob".into()), false));
                assert_ne!(label(app), start_countdown::CANCEL_LABEL);
            }
            assert_eq!(label(&mut host), "START MATCH", "ready to start again");
            assert_eq!(server.lobby().phase, SessionPhase::Lobby);
        }
    }

    /// The seat fields an army of its team's side, the player may pick any of the five, and the
    /// skirmish setup comes back afterwards.
    #[test]
    fn a_seat_takes_any_army_and_gives_the_skirmish_one_back() {
        let server = server(TeamSize::OneVOne);
        let ann = join(&server, "Ann");
        let mut app = room_app(&server, "Bob", 1920.0, 1080.0);
        let army = |app: &App| local_faction(state(app));
        assert_eq!(army(&app), Faction::Soviet);
        update_until(&mut app, |app| army(app) == Faction::Wehrmacht);
        update_until(&mut app, |_| server.lobby().seats[1].commanders.len() == 3);
        let blocked = |app: &App| match_pane::start_blocker(state(app));
        for (code, legal) in [("west_german", true), ("aef", false), ("british", false), ("soviet", false), ("german", true)] {
            let row = LobbyButton::FactionPick(Faction::all().iter().position(|f| f.code() == code).unwrap() as u8);
            {
                let mut lobby = app.world_mut().resource_mut::<LobbyState>();
                apply_button(&mut lobby, LobbyButton::Faction(1));
                assert_eq!(lobby.faction_picker_slot, Some(1), "the picker opens");
                let shown = button_style(&lobby, &[], row).2;
                assert!(shown, "{code} is on offer");
                apply_button(&mut lobby, row);
            }
            update_until(&mut app, |_| server.lobby().seats[1].faction_code == code);
            (0..4).for_each(|_| app.update());
            assert_eq!(army(&app).code(), code, "the seat shows what was picked");
            let warning = find_warning(&mut app);
            assert_eq!(server.lobby().army_conflict().is_none(), legal, "{code}");
            // Ann's army is hidden from Bob, so only Ann, who hosts, is told.
            assert!(blocked(&app).is_none() && !warning, "{code}");
            assert_eq!(can_start(&server.lobby(), ann.player_id()).1, legal, "{code}");
        }
        app.world_mut().resource_mut::<SessionPeerBridge>().detach();
        (0..2).for_each(|_| app.update());
        assert_eq!(army(&app), Faction::Soviet);
        assert!(state(&app).army_before_online.is_none());
    }

    fn find_warning(app: &mut App) -> bool {
        let plate = with::<match_pane::LobbyStartWarning>(app)[0];
        rect_of(app.world(), plate).is_some()
    }

    /// Everybody changes teams on their own, the host moves the others, and an army goes to
    /// the side its new team fights on.
    #[test]
    fn players_switch_teams_and_the_host_moves_the_others() {
        let server = server(TeamSize::TwoVTwo);
        let mut app = room_app(&server, "Ann", 1920.0, 1080.0);
        let _bob = join(&server, "Bob");
        let team = |name: &str| server.lobby().seats.iter().find(|s| s.name == name).map(|s| s.team);
        let place = |app: &App, name: &str| {
            let sits = |s: &LobbySlot| matches!(&s.controller, SlotController::Human { name: n, .. } if n == name);
            state(app).lobby.slots.iter().position(sits)
        };
        let shown = |app: &App, name: &str, team: usize| place(app, name).is_some_and(|at| at % 2 == team);
        update_until(&mut app, |app| shown(app, "Bob", 1));
        app.update();
        let at = place(&app, "Bob").unwrap() as u8;
        assert!(visible(&mut app, LobbyButton::Team(at)), "the host moves Bob");
        let bobs = find(&mut app, LobbyButton::Team(at));
        press(&mut app, bobs);
        update_until(&mut app, |app| shown(app, "Bob", 0));
        assert_eq!((team("Ann"), team("Bob")), (Some(0), Some(0)));

        app.update();
        let own = place(&app, "Ann").unwrap() as u8;
        let own = find(&mut app, LobbyButton::Team(own));
        press(&mut app, own);
        update_until(&mut app, |app| shown(app, "Ann", 1));
        update_until(&mut app, |app| !local_faction(state(app)).is_allies());
        assert_eq!(server.lobby().army_conflict(), None);
    }

    /// The host swaps the sides of the map: the server says so and the pins change ends.
    #[test]
    fn the_host_of_a_room_swaps_the_map_sides() {
        let server = server(TeamSize::OneVOne);
        let mut app = room_app(&server, "Ann", 1920.0, 1080.0);
        update_until(&mut app, |app| state(app).session_view.is_some());
        app.update();
        assert_eq!(state(&app).local_start_side(), 0);
        for side in [1, 0] {
            let swap = find(&mut app, LobbyButton::SwapSides);
            press(&mut app, swap);
            update_until(&mut app, |app| state(app).local_start_side() == side);
            assert_eq!(server.lobby().sides_swapped, side == 1);
        }
        // A guest has no such button to press.
        let guest = room_app(&server, "Bob", 1280.0, 720.0);
        let mut guest = guest;
        update_until(&mut guest, |app| state(app).session_view.is_some());
        guest.update();
        assert!(!visible(&mut guest, LobbyButton::SwapSides));
    }

    /// Two teams on one side: the lobby says so and Start stays dark.
    #[test]
    fn an_illegal_line_up_is_named_and_cannot_start() {
        let server = server(TeamSize::OneVOne);
        let ann = join(&server, "Ann");
        let _bob = join(&server, "Bob");
        let mut session = server.lobby();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        project(&mut state, &session, ann.player_id());
        assert!(can_start(&session, ann.player_id()).1);
        assert_eq!(match_pane::start_blocker(&state), None);
        session.seats[1].faction_code = "british".into();
        project(&mut state, &session, ann.player_id());
        assert!(!can_start(&session, ann.player_id()).1);
        let line = match_pane::start_blocker(&state).unwrap();
        assert!(line.starts_with("CANNOT START: both teams have Allied armies"), "{line}");
        apply_button(&mut state, LobbyButton::Start);
        assert!(state.pending_launch.is_none(), "and nothing starts");
        leave(&mut state);
    }

    /// A server that keeps the seat's army (automatch) is believed, not asked forever.
    #[test]
    fn a_refused_army_is_dropped_for_the_seats_own() {
        let server = server(TeamSize::OneVOne);
        let peer = join(&server, "Ann");
        let mut session = peer.lobby().unwrap().clone();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let mut room = SessionRoom::default();
        project(&mut state, &session, peer.player_id());
        session_view::choose_army(&mut state, "british");
        let sent = loadout_to_publish(&mut state, &mut room);
        let Some(NetMsg::SetLoadout { faction_code, commanders, bulletins }) = sent else { panic!("{sent:?}") };
        assert_eq!(faction_code.as_deref(), Some("british"));
        assert_eq!(loadout_to_publish(&mut state, &mut room), None, "sent once");
        session.seats[0].commanders = commanders.unwrap();
        session.seats[0].bulletins = bulletins.unwrap();
        project(&mut state, &session, peer.player_id());
        let next = loadout_to_publish(&mut state, &mut room);
        assert!(matches!(next, Some(NetMsg::SetLoadout { faction_code: Some(ref f), .. }) if f == "soviet"), "{next:?}");
        assert_eq!(local_faction(&state), Faction::Soviet);
    }

    #[test]
    fn the_room_fits_every_window() {
        let names = ["Ann", "Bob", "Cat", "Dan", "Eve", "Fay", "Gus", "Hal"];
        check_room(names.map(String::from), |_| server(TeamSize::FourVFour));
    }

    /// The same with the map between the teams, a countdown, badges and the longest names.
    #[test]
    fn the_automatch_room_fits_every_window() {
        let names = std::array::from_fn(|i| format!("{} {i}", &LONG[..30]));
        check_room(names, |names| automatch(TeamSize::FourVFour, &names.each_ref().map(String::as_str)));
    }

    /// A full 4v4 room fits every window: cards apart, nothing cut, buttons on screen.
    fn check_room(names: [String; 8], open: impl Fn(&[String; 8]) -> GameServer) {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let server = open(&names);
            let mut app = room_app(&server, &names[0], w, h);
            let mut others: Vec<GamePeer> = names[1..].iter().map(|n| join(&server, n)).collect();
            // The wordiest loadout there is.
            let longest = |mut rows: Vec<(usize, u32)>| -> Option<Vec<String>> {
                rows.sort_unstable_by(|a, b| b.cmp(a));
                Some(rows.into_iter().take(3).map(|(_, id)| id.to_string()).collect())
            };
            for peer in &mut others {
                let commanders = poz2_sim::protocol::RETAIL_COMMANDERS.iter().map(|c| (c.name.len(), c.server_id)).collect();
                let bulletins = poz2_sim::protocol::RETAIL_BULLETINS.iter().map(|b| (b.name.len(), b.server_id)).collect();
                let (commanders, bulletins) = (longest(commanders), longest(bulletins));
                peer.send(NetMsg::SetLoadout { faction_code: None, commanders, bulletins }).unwrap();
            }
            let mut chat = app.world_mut().resource_mut::<ChatState>();
            (0..6).for_each(|i| chat.push_incoming(LONG.into(), format!("line {i}"), true));
            update_until(&mut app, |app| {
                app.world().resource::<SessionPeerBridge>().lobby.as_ref().is_some_and(|l| l.occupied().count() == 8)
                    && server.lobby().seats.iter().all(|seat| seat.commanders.len() == 3)
            });
            for _ in 0..6 {
                app.update();
            }
            let screen = Rect::new(0.0, 0.0, w, h);
            let k = 1.0 / app.world().resource::<UiScale>().0;
            let screen = Rect { min: screen.min * k, max: screen.max * k };
            // The seat cards beside each other, and every button that is no part of one.
            let mut boxes: Vec<Rect> = Vec::new();
            let cards = with::<LobbySlotRow>(&mut app);
            let on_card = |app: &App, e: Entity| {
                let mut up = Some(e);
                while let Some(at) = up {
                    if cards.contains(&at) {
                        return true;
                    }
                    up = app.world().get::<Parent>(at).map(Parent::get);
                }
                false
            };
            let buttons: Vec<Entity> = with::<LobbyButton>(&mut app).into_iter().filter(|e| !on_card(&app, *e)).collect();
            // The cards of a full team scroll in their column.
            let seen = |e: Entity| {
                let rect = rect_of(app.world(), e)?;
                let Some(clip) = app.world().get::<bevy::ui::CalculatedClip>(e) else { return Some(rect) };
                let seen = rect.intersect(Rect { min: clip.clip.min * k, max: clip.clip.max * k });
                (!seen.is_empty()).then_some(seen)
            };
            for rect in cards.iter().chain(&buttons).filter_map(|e| seen(*e)) {
                assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {rect:?} off screen");
                for other in &boxes {
                    assert!(!overlap(rect, *other), "{w}x{h}: {rect:?} over {other:?}");
                }
                boxes.push(rect);
            }
            assert!(boxes.len() >= 4 + 3, "{w}x{h}: {} boxes", boxes.len());
            for text in with::<Text>(&mut app).into_iter().filter(|e| crate::ui_chrome_tests::shown(app.world(), *e)) {
                let Some(rect) = rect_of(app.world(), text) else { continue };
                let line = &app.world().get::<Text>(text).unwrap().0;
                let scrolls = app.world().get::<bevy::ui::CalculatedClip>(text).is_some();
                assert!(scrolls || (rect.min.y >= screen.min.y && rect.max.y <= screen.max.y), "{w}x{h}: '{line}' off screen");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }
}
