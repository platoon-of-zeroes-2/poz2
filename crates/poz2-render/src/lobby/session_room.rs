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
    let open = session.seats.iter().filter(|s| s.is_free()).count();
    let host = session.lobby_host.and_then(|id| crate::player_names::name_in(session, id)).map(|name| sanitize_display_name(&name));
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
        (true, 0) if may_draft(session) => "Every seat is taken: draft teams and the map, or start now.".into(),
        (true, 0) => "Every seat is taken: start when you like.".into(),
        (true, n) => format!("Waiting for {n} more player(s). You can start once both teams have one."),
        (false, _) => format!("{} starts the match.", host.unwrap_or_else(|| "The host".into())),
    }
}

/// A draft gives out seats to people, so there has to be one in every seat.
fn may_draft(session: &SessionLobby) -> bool {
    let person = |s: &SessionSeat| s.ai_difficulty.is_none() && s.status != SeatStatus::Open;
    session.team_size != poz2_net::TeamSize::OneVOne && session.seats.iter().all(person)
}

/// Whether the draft and the start are enabled: for the lobby host only, and only when the server
/// would accept it.
pub(super) fn can_start(session: &SessionLobby, me: Option<PlayerId>) -> (bool, bool) {
    let host = me.is_some() && session.lobby_host == me && teams_open(session) && session.launch_countdown_ms.is_none();
    let both = (0..2).all(|team| session.occupied().any(|s| s.team == team));
    let legal = session.army_conflict().is_none();
    (host && may_draft(session), host && both && legal)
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
pub(crate) mod tests {
    use super::*;
    use super::session_view::{SessionLine, leave, project, sync_session_panels, sync_session_view};
    use crate::main_menu::MainMenu;
    use crate::player_cards::PlayerCardRegistry;
    use crate::ui_button::Interaction;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, with};
    use poz2_net::{GamePeer, GameServer, PeerConfig, PrivateEloStore, SessionConfig, TeamSize};
    use std::time::{Duration, Instant};

    fn server(size: TeamSize) -> GameServer {
        let cfg = SessionConfig { team_size: size, tick_hz: 0, ..SessionConfig::default() };
        GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap()
    }

    pub(crate) fn join(server: &GameServer, name: &str) -> GamePeer {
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
        app.add_message::<crate::audio::GameSfx>();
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
    pub(crate) fn pump(mut bridge: ResMut<SessionPeerBridge>, mut state: ResMut<LobbyState>, mut chat: ResMut<ChatState>) {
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
    pub(crate) fn automatch(size: TeamSize, names: &[&str]) -> GameServer {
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

    /// Two players of one name on the seats have their tags, and nobody else has one.
    #[test]
    fn only_namesakes_have_a_tag_on_the_seats() {
        let server = automatch(TeamSize::TwoVTwo, &["Anna", "Boris", "Anna"]);
        let ann = join(&server, "Anna");
        let mut session = ann.lobby().unwrap().clone();
        let names = |session: &SessionLobby| {
            let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
            project(&mut state, session, Some(0));
            let person = |slot: &LobbySlot| match &slot.controller {
                SlotController::Human { name, .. } => Some(name.clone()),
                _ => None,
            };
            state.lobby.slots.iter().filter_map(person).collect::<Vec<_>>()
        };
        for (i, seat) in session.seats.iter_mut().enumerate().filter(|(_, seat)| seat.ai_difficulty.is_none()) {
            seat.status = SeatStatus::Connected;
            let card = seat.card.as_mut().unwrap();
            let key = format!("{:064x}", i + 1);
            card.player_id = poz2_net::player_id_from_pubkey(&key);
            card.discriminator = poz2_net::discriminator_from_pubkey(&key);
        }
        let tag = |i: usize| session.seats[i].card.as_ref().unwrap().discriminator.clone().unwrap();
        let mut want = vec![format!("Anna#{}", tag(0)), "Boris".to_string(), format!("Anna#{}", tag(2))];
        let mut seen = names(&session);
        want.sort();
        seen.sort();
        assert_eq!(seen, want);
        session.seats[2].name = "Clara".into();
        let mut seen = names(&session);
        seen.sort();
        assert_eq!(seen, ["Anna", "Boris", "Clara"]);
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
        // The rank stands in front of it, with the place on the ladder.
        assert_eq!(text_of(&mut app, LobbyTextRole::SeatLine(0)), "[P1] [US]  \u{b7}  in the lobby");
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

        // The others are let down, so it is asked first.
        let button = find(&mut app, LobbyButton::LeaveRoom);
        press(&mut app, button);
        app.update();
        assert!(state(&app).leave_prompt.is_some() && app.world().resource::<SessionPeerBridge>().is_attached());
        session_view::leave(&mut app.world_mut().resource_mut::<LobbyState>());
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
    /// and the row of the rules changes it from then on. A guest reads it.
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

    /// The host's room is set up with the controls of their own lobby, and everybody in it sees
    /// the same.
    #[test]
    fn the_host_changes_map_ai_and_size_and_the_guest_sees_it() {
        let server = server(TeamSize::ThreeVThree);
        let mut host = room_app(&server, "Ann", 1920.0, 1080.0);
        let mut guest = room_app(&server, "Bob", 1280.0, 720.0);
        for app in [&mut host, &mut guest] {
            let maps = [("mp/2p_duel.sgb", 2), ("mp/4p_field.sgb", 4), ("mp/8p_steppe.sgb", 8)];
            let mut state = app.world_mut().resource_mut::<LobbyState>();
            state.catalog = maps.map(|(path, players)| host_mode::tests::installed(path, players)).to_vec();
        }
        let both = |host: &mut App, guest: &mut App, done: &dyn Fn(&LobbyState) -> bool| {
            for app in [host, guest] {
                update_until(app, |app| state(app).session_view.is_some() && done(state(app)));
                app.update();
            }
        };
        both(&mut host, &mut guest, &|state| state.session_view.as_ref().unwrap().session.occupied().count() == 2);

        // The drawn map is one neither of them has: it is named, and nobody sees one of their own.
        let drawn = server.lobby().map.unwrap();
        for app in [&mut host, &mut guest] {
            assert_eq!((state(app).selected_map_path.as_str(), state(app).lobby.map_path.as_str()), (drawn.as_str(), drawn.as_str()));
            assert_eq!(text_of(app, LobbyTextRole::MapTitle), ellipsize_chars(&drawn, MAP_FILE_CHARS));
            assert!(find_warning(app) && text_of(app, LobbyTextRole::Blocker).contains("You do not have this server's map"));
            assert!(text_of(app, LobbyTextRole::Status).contains(&drawn));
        }
        apply_button(&mut host.world_mut().resource_mut::<LobbyState>(), LobbyButton::Start);
        (0..5).for_each(|_| host.update());
        assert_eq!(server.lobby().launch_countdown_ms, None, "it cannot be played here, so it is not started");

        // A map for four people makes the room one for four.
        let pick = |app: &mut App, path: &str| {
            let mut state = app.world_mut().resource_mut::<LobbyState>();
            assert!(may_change_map(&state));
            state.draft_map_path = path.into();
            select_draft_map(&mut state);
        };
        assert!(visible(&mut host, LobbyButton::OpenMap));
        pick(&mut host, "mp/4p_field.sgb");
        both(&mut host, &mut guest, &|state| state.selected_map_path == "mp/4p_field.sgb" && state.lobby.slots.len() == 4);
        assert_eq!((server.lobby().team_size, find_warning(&mut host)), (TeamSize::TwoVTwo, false));
        // A larger one does not make it larger.
        pick(&mut host, "mp/8p_steppe.sgb");
        both(&mut host, &mut guest, &|state| state.selected_map_path == "mp/8p_steppe.sgb");
        assert_eq!(server.lobby().team_size, TeamSize::TwoVTwo);

        // A computer in Team 2, its army and its level.
        let add = find(&mut host, LobbyButton::AddCpu(1));
        press(&mut host, add);
        let ai = |state: &LobbyState| state.lobby.slots.iter().position(|s| s.controller == SlotController::TacticalAi);
        both(&mut host, &mut guest, &|state| ai(state).is_some());
        let at = ai(state(&host)).unwrap();
        assert_eq!(at % 2, 1, "in Team 2");
        assert!(!hidden_armies::army_hidden(state(&host), at), "the host picks it, so the host sees it");
        for button in [LobbyButton::Controller(at as u8), LobbyButton::AiLevelUp(at as u8), LobbyButton::Remove(at as u8)] {
            assert!(visible(&mut host, button), "{button:?}");
        }
        let level = state(&host).lobby.slots[at].ai_level;
        let up = find(&mut host, LobbyButton::AiLevelUp(at as u8));
        press(&mut host, up);
        both(&mut host, &mut guest, &|state| state.lobby.slots[at].ai_level == level + 1);
        {
            let mut lobby = host.world_mut().resource_mut::<LobbyState>();
            apply_button(&mut lobby, LobbyButton::Faction(at as u8));
            assert_eq!(lobby.faction_picker_slot, Some(at as u8), "{}", lobby.status_text);
            let okw = Faction::all().iter().position(|army| *army == Faction::Okw).unwrap();
            apply_button(&mut lobby, LobbyButton::FactionPick(okw as u8));
        }
        both(&mut host, &mut guest, &|state| state.lobby.slots[at].faction_code == Faction::Okw.code());
        assert_eq!(state(&host).lobby.slots[at].ai_level, level + 1, "the level stays");

        // Open, closed, and the computer again.
        let controller = find(&mut host, LobbyButton::Controller(at as u8));
        for (label, line) in [("Open", "waiting for a player"), ("Closed", "nobody can sit here"), ("CPU - Tactical AI", "AI level")] {
            press(&mut host, controller);
            for app in [&mut host, &mut guest] {
                for _ in 0..400 {
                    app.update();
                    if text_of(app, LobbyTextRole::SeatLine(at as u8)).contains(line) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                app.update();
                assert_eq!(text_of(app, LobbyTextRole::PlayerName(at as u8)), label);
                assert!(text_of(app, LobbyTextRole::SeatLine(at as u8)).contains(line), "{line}");
                assert_eq!(cut_texts(app), Vec::<String>::new());
            }
            let kind = if line == "AI level" { "Computer" } else { label };
            assert_eq!(text_of(&mut host, LobbyTextRole::Controller(at as u8)), kind);
        }

        // Two people do not fit into one team of a 1v1. The size goes up and down by one, and what
        // still has a seat stays.
        host.world_mut().resource_mut::<LobbyState>().status_text.clear();
        let bobs = state(&host).lobby.slots.iter().position(|s| Some(s.player_id) != state(&host).session_view.as_ref().unwrap().me
            && matches!(s.controller, SlotController::Human { .. })).unwrap();
        apply_button(&mut host.world_mut().resource_mut::<LobbyState>(), LobbyButton::Team(bobs as u8));
        both(&mut host, &mut guest, &|state| {
            state.lobby.slots.iter().filter(|s| s.team == 0 && matches!(s.controller, SlotController::Human { .. })).count() == 2
        });
        pick(&mut host, "mp/2p_duel.sgb");
        let refused = &state(&host).status_text;
        assert!(refused.contains("1v1 map") && refused.contains("Team 1 has 2 players"), "{refused}");
        let steps = [
            (LobbyButton::RoomSize, TeamSize::ThreeVThree),
            (LobbyButton::RoomSize, TeamSize::FourVFour),
            (LobbyButton::RoomSize, TeamSize::FourVFour),
            (LobbyButton::RoomSizeDown, TeamSize::ThreeVThree),
            (LobbyButton::RoomSizeDown, TeamSize::TwoVTwo),
            (LobbyButton::RoomSizeDown, TeamSize::TwoVTwo),
        ];
        for (button, want) in steps {
            assert!(visible(&mut host, button));
            let size = find(&mut host, button);
            press(&mut host, size);
            both(&mut host, &mut guest, &|state| state.session_view.as_ref().unwrap().session.team_size == want);
            assert_eq!(text_of(&mut host, LobbyTextRole::RoomSize), format!("SIZE: {}", want.label()));
            assert_eq!(state(&guest).lobby.slots.len(), want.seats());
            both(&mut host, &mut guest, &|state| state.selected_map_path == "mp/8p_steppe.sgb");
            assert_eq!(server.lobby().map.as_deref(), Some("8p_steppe"), "it has the seats, so it stays");
            assert!(ai(state(&host)).is_some() && cut_texts(&mut host).is_empty());
        }
        assert!(state(&host).status_text.contains("Team 1 has 2 players"), "{}", state(&host).status_text);
        // A map that is too small gives way to one the server has for that size.
        pick(&mut host, "mp/4p_field.sgb");
        both(&mut host, &mut guest, &|state| state.selected_map_path == "mp/4p_field.sgb");
        apply_button(&mut host.world_mut().resource_mut::<LobbyState>(), LobbyButton::RoomSize);
        both(&mut host, &mut guest, &|state| state.session_view.as_ref().unwrap().session.team_size == TeamSize::ThreeVThree);
        assert_ne!(server.lobby().map.as_deref(), Some("4p_field"));
    }

    /// The map has to be the very one: a file whose name only holds the other's is another match.
    #[test]
    fn a_map_with_a_similar_name_is_not_the_servers_map() {
        let server = server(TeamSize::TwoVTwo);
        let mut session = server.lobby();
        session.map = Some("4p_foo".into());
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.catalog = ["mp/4p_foo_v2/4p_foo_v2.sgb", "mp/4p_foo/other.sgb"].map(|path| host_mode::tests::installed(path, 4)).to_vec();
        project(&mut state, &session, Some(1));
        let why = "You do not have this server's map: 4p_foo";
        assert_eq!(state.session_view.as_ref().unwrap().map_problem(), Some(why));
        assert_eq!((state.selected_map_path.as_str(), state.lobby.map_path.as_str()), ("4p_foo", "4p_foo"));
        assert_eq!(crate::session_launch_request(&session, Some(1), &state).unwrap_err(), why);

        state.catalog.push(host_mode::tests::installed("mp/4P_Foo.sgb", 4));
        session.match_id += 1;
        project(&mut state, &session, Some(1));
        assert_eq!(state.selected_map_path, "mp/4P_Foo.sgb");
        assert_eq!(crate::session_launch_request(&session, Some(1), &state).unwrap().map_path, "mp/4P_Foo.sgb");
    }

    /// A match that starts on a map the player does not have goes on without them, and the menu
    /// they are back in says why. Any other end of a room is not put down to the map.
    #[test]
    fn a_match_on_a_missing_map_sends_the_player_home_with_the_reason() {
        for started in [true, false] {
            let cfg = SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() };
            let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
            // Bob hosts the room and has the map; Ann's game is the real one.
            let mut bob = join(&server, "Bob");
            let mut app = host_mode::tests::live_app("Ann");
            let addr = server.local_addr().to_string();
            online::request_session(&mut app.world_mut().resource_mut::<LobbyState>(), addr, None, false, None);
            update_until(&mut app, |app| state(app).session_view.is_some());
            assert!(!app.world().resource::<MainMenu>().shown);
            let why = format!("You do not have this server's map: {}", server.lobby().map.unwrap());
            assert_eq!(state(&app).session_view.as_ref().unwrap().map_problem(), Some(why.as_str()));
            if started {
                bob.send(NetMsg::ForceStart).unwrap();
            } else {
                drop(server);
            }
            update_until(&mut app, |app| {
                bob.poll();
                !app.world().resource::<SessionPeerBridge>().is_attached()
            });
            (0..3).for_each(|_| app.update());
            assert!(app.world().resource::<MainMenu>().shown);
            assert!(state(&app).pending_launch.is_none() && state(&app).session_view.is_none());
            assert_eq!(state(&app).selected_map_path, "maps/test.sgb", "their own setup is back");
            let said = &app.world().resource::<online::OnlineState>().host_status;
            assert_eq!(said.contains(&why), started, "{said}");
            assert!(!said.is_empty(), "the menu never leaves them guessing");
        }
    }

    /// The same in a match the queue found, whose room the War Room has the word about: it knows
    /// nothing of the map, so the reason is given here.
    #[test]
    fn a_found_match_on_a_missing_map_says_so_as_well() {
        let seat = |(team, name): (usize, &str)| poz2_net::ReservedSeat {
            name: name.into(),
            team: team as u8,
            faction_code: ["soviet", "german"][team].into(),
            ..Default::default()
        };
        // It starts as soon as both are there.
        let plan = poz2_net::AutomatchPlan {
            map: "2p_somewhere".into(),
            seats: ["Anna", "Boris"].into_iter().enumerate().map(seat).collect(),
            countdown_ms: 0,
            ..Default::default()
        };
        let cfg = SessionConfig {
            team_size: TeamSize::OneVOne,
            tick_hz: 0,
            start_countdown_ms: 0,
            automatch: Some(plan),
            ..SessionConfig::default()
        };
        let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
        let mut app = host_mode::tests::live_app("Anna");
        let port = server.local_addr().port();
        app.world_mut().resource_scope(|world, mut online: Mut<online::OnlineState>| {
            online.matchmaker = format!("127.0.0.1:{}", port + 1);
            let call = poz2_net::DirectoryMsg::MatchFound {
                mode: TeamSize::OneVOne,
                map: "2p_somewhere".into(),
                port,
                team: 0,
                roster: [vec![("Anna".into(), "soviet".into())], vec![("Boris".into(), "german".into())]],
                room_id: poz2_net::room_id_of(server.session_id()),
                team_elo: [1200.0; 2],
                rated: true,
            };
            online::apply_mm_message(&mut online, &mut world.resource_mut::<LobbyState>(), call);
        });
        update_until(&mut app, |app| state(app).session_view.as_ref().is_some_and(|view| view.map_problem().is_some()));
        let mut boris = join(&server, "Boris");
        update_until(&mut app, |app| {
            boris.poll();
            !app.world().resource::<SessionPeerBridge>().is_attached()
        });
        (0..3).for_each(|_| app.update());
        assert!(app.world().resource::<MainMenu>().shown && state(&app).session_view.is_none());
        let said = &app.world().resource::<online::OnlineState>().host_status;
        assert!(said.contains("You do not have this server's map: 2p_somewhere"), "{said}");
    }

    /// Whoever does not host reads all of it and changes none of it.
    #[test]
    fn a_guest_has_none_of_the_hosts_controls() {
        let server = server(TeamSize::TwoVTwo);
        let mut ann = join(&server, "Ann");
        ann.send(NetMsg::SetSeatAi { player_id: 4, difficulty: Some(5), faction: None, closed: false }).unwrap();
        let mut guest = room_app(&server, "Bob", 1920.0, 1080.0);
        let ai = |app: &App| state(app).lobby.slots.iter().position(|s| s.controller == SlotController::TacticalAi);
        update_until(&mut guest, |app| state(app).session_view.is_some() && ai(app).is_some());
        guest.update();
        let ai = ai(&guest).unwrap() as u8;
        let seats = [LobbyButton::Controller, LobbyButton::Remove, LobbyButton::AiLevel, LobbyButton::AiLevelUp, LobbyButton::AiLevelDown];
        let room = [LobbyButton::OpenMap, LobbyButton::RoomSize, LobbyButton::RoomSizeDown, LobbyButton::AddCpu(0), LobbyButton::AddCpu(1)];
        for button in (0..4).flat_map(|seat| seats.map(|button| button(seat))).chain(room) {
            assert!(!visible(&mut guest, button), "{button:?}");
        }
        let before = server.lobby();
        let mut lobby = guest.world_mut().resource_mut::<LobbyState>();
        for button in seats.map(|button| button(ai)).into_iter().chain(room) {
            apply_button(&mut lobby, button);
        }
        apply_button(&mut lobby, LobbyButton::Faction(ai));
        assert_eq!((lobby.faction_picker_slot, lobby.status_text.as_str()), (None, "The host picks the armies of the AI."));
        assert!(!lobby.map_modal_open);
        (0..10).for_each(|_| guest.update());
        assert_eq!(server.lobby(), before);
    }

    /// A server that does not say it runs this build would hang up on a message it does not know,
    /// so its host is offered none of them.
    #[test]
    fn a_server_on_another_build_offers_none_of_it() {
        let server = server(TeamSize::TwoVTwo);
        let ann = join(&server, "Ann");
        let mut session = server.lobby();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let offered = |state: &LobbyState| {
            [LobbyButton::OpenMap, LobbyButton::RoomSize, LobbyButton::AddCpu(1), LobbyButton::Controller(1)]
                .map(|button| button_style(state, &[], button).2)
        };
        project(&mut state, &session, ann.player_id());
        assert_eq!(offered(&state), [true; 4]);
        for build in ["", "0.96.1+0000001"] {
            session.server_build = build.into();
            project(&mut state, &session, ann.player_id());
            assert!(state.sets_rules(), "what every server knows stays");
            assert_eq!(offered(&state), [false; 4], "{build:?}");
            state.apply_m41_button(M41LobbyButton::Spectating);
            assert!(state.status_text.contains("has not said"), "{}", state.status_text);
            assert_eq!(state.m41_text(M41LobbyText::Spectating), "Set by the Server");
        }
        // Nor while the start is counted down to.
        session.server_build = poz2_version::wire_version();
        session.launch_countdown_ms = Some(3000);
        project(&mut state, &session, ann.player_id());
        assert_eq!(offered(&state), [false; 4]);
    }

    /// A draft hands out seats to people. While one is under way there is no map, and the player's
    /// own is not shown in its place.
    #[test]
    fn a_room_with_a_computer_or_without_a_map_says_so() {
        let server = server(TeamSize::TwoVTwo);
        let peers = ["Ann", "Bob", "Cid"].map(|name| join(&server, name));
        let mut session = server.lobby();
        let me = peers[0].player_id();
        session.seats[3].status = SeatStatus::AiTakeover;
        session.seats[3].ai_difficulty = Some(5);
        assert_eq!(can_start(&session, me), (false, true));
        assert_eq!(room_status(&session, me), "Every seat is taken: start when you like.");
        (session.seats[3].status, session.seats[3].ai_difficulty) = (SeatStatus::Open, None);
        assert!(room_status(&session, me).contains("1 more player"));
        session.seats[3].closed = true;
        assert_eq!(can_start(&session, me), (false, true), "the match is played without that seat");
        assert_eq!(room_status(&session, me), "Every seat is taken: start when you like.");

        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        session.map = None;
        project(&mut state, &session, me);
        assert_eq!((state.selected_map_path.as_str(), state.lobby.map_path.as_str()), ("", ""));
        assert_eq!(role_text(&state, &[], LobbyTextRole::MapTitle).0, "Map to be drawn");
        assert!(match_pane::start_blocker(&state).is_none(), "nothing is missing");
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

    /// Issue #113: an automatch draws one of the armies ticked. Whichever it is, the seat gets the
    /// commanders and bulletins saved for that army, not those of the one looked at before.
    #[test]
    fn the_army_the_match_drew_brings_its_own_saved_loadout() {
        let server = automatch(TeamSize::OneVOne, &["Ann", "Bob"]);
        let peer = join(&server, "Ann");
        let me = peer.player_id();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let armies = [Faction::Soviet, Faction::UsForces, Faction::British, Faction::Wehrmacht, Faction::Okw];
        // The other way round than an army has them by itself.
        let saved = armies.map(|army| {
            let (mut commanders, mut bulletins) = (army.default_retail_commanders(), default_retail_bulletins(army));
            commanders.reverse();
            bulletins.reverse();
            let picks = FactionLoadout { commanders, bulletins };
            state.profiles.set_loadout(army, picks);
            picks
        });
        // The lobby opens on the Soviets with their own picks, so they come second.
        for looked_at in ["german", "soviet"] {
            for (army, picks) in armies.into_iter().zip(&saved) {
                field_army(&mut state, looked_at);
                let mut session = peer.lobby().unwrap().clone();
                session.is_automatch = true;
                let seat = session.seats.iter_mut().find(|seat| Some(seat.player_id) == me).unwrap();
                seat.faction_code = army.code().into();
                project(&mut state, &session, me);
                assert_eq!(local_faction(&state), army, "looked at {looked_at}");
                let Some(NetMsg::SetLoadout { faction_code, commanders, bulletins }) =
                    loadout_to_publish(&mut state, &mut SessionRoom::default())
                else {
                    panic!("{army:?}: nothing is sent")
                };
                assert_eq!(faction_code.as_deref(), Some(army.code()));
                let ids = |ids: &[u32]| ids.iter().map(u32::to_string).collect::<Vec<_>>();
                assert_eq!(commanders, Some(ids(&picks.commanders)), "{army:?}");
                assert_eq!(bulletins, Some(ids(&picks.bulletins.map(Option::unwrap))), "{army:?}");
                leave(&mut state);
            }
        }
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
                    up = app.world().get::<ChildOf>(at).map(ChildOf::parent);
                }
                false
            };
            let buttons: Vec<Entity> = with::<LobbyButton>(&mut app).into_iter().filter(|e| !on_card(&app, *e)).collect();
            // The cards of a full team scroll in their column.
            let seen = |e: Entity| {
                let rect = rect_of(app.world(), e)?;
                let Some(clip) = app.world().get::<bevy::ui::CalculatedClip>(e) else { return Some(rect) };
                let seen = rect.intersect({
                    let cut = crate::engine_helpers::clip_box(clip);
                    Rect { min: cut.min * k, max: cut.max * k }
                });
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
