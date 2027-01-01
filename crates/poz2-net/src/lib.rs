//! Host-authoritative multiplayer for POZ2: lobby sync and deterministic mid-match rejoin.
//!
//! Frames are a 4-byte big-endian length prefix (16 MiB cap) plus one JSON [`NetMessage`].
//! [`NetHost`] and [`NetClient`] park their sockets on background threads so a Bevy frame loop
//! can poll them without an async runtime.
//!
//! # Milestone 40 sessions
//!
//! [`GameServer`] (dedicated `poz2-server` binary or the client-host fallback) and
//! [`GamePeer`] speak [`NetMsg`] for 2v2 / 3v3 / 4v4 matches with spectators: reconnect tokens,
//! AI takeover after a grace window and snapshot handback, self-healing desync recovery
//! ([`NetMsg::ResyncSnapshot`]), live host failover to the lowest willing peer, the ranked
//! rotation draft ([`draft`]) and private Elo ([`PrivateEloStore`]). The relay core
//! ([`SessionCore`]) is sim-agnostic and IO-free.

mod ai_brackets;
pub mod automatch;
mod chat;
mod client;
mod crowd;
pub mod coh2_import;
mod custom_rooms;
pub mod device_pairing;
mod direct_messages;
pub mod default_server;
pub mod directory;
pub mod draft;
mod elo;
pub mod friends;
pub mod geoip;
mod host;
pub mod identity;
pub mod ladder;
pub mod matchmaker;
pub mod metrics;
mod outbox;
#[cfg(feature = "p2p")]
pub mod p2p;
mod peer;
mod ping;
mod protocol;
mod reject;
pub mod release_sync;
pub mod room_code;
pub mod room_registry;
mod server;
mod session;
mod session_hub;
mod session_proto;
mod sides;
mod start_countdown;
mod stats_check;

pub use ai_brackets::{AI_BRACKETS, AiBrackets, AiLevels, ai_bracket};
pub use automatch::{
    AutomatchConfig, AutomatchPairing, AutomatchQueue, AutomatchRequest, AutomatchSearch, MAX_PARTY, ModeQueueCount,
    PARTY_CODE_LEN, PartyBook, PartyMember, PartyProfile, PartyView, PoolArmy, QueueStatus, QueuedPlayer, SearchOptions,
    SearchStatus, normalize_party_code,
};
pub use chat::{CHAT_BURST, CHAT_WINDOW_MS, MAX_CHAT_CHARS};
pub use client::NetClient;
pub use coh2_import::{Coh2Standings, parse_relic_personal_stat, rank_to_seed_elo};
pub use custom_rooms::CustomRooms;
pub use default_server::{DEFAULT_SERVER, default_server_addr};
pub use device_pairing::{DEVICE_CODE_TTL, DeviceBundle, DeviceCode, DevicePairingRefusal, SealedBundle};
pub use direct_messages::{
    DIRECT_MESSAGE_BURST, DIRECT_MESSAGE_WINDOW_MS, DIRECT_MESSAGES_FILE, DIRECT_MESSAGES_KEPT, DIRECT_MESSAGES_LISTED,
    DIRECT_MESSAGES_PREVIEW, DIRECT_MESSAGES_SCHEMA, DirectConversation, DirectMessage, DirectMessageRefusal,
    MAX_DIRECT_MESSAGE_CHARS,
};
pub use directory::{
    BrowserFilter, CommunityDirectory, CommunityServer, DeviceView, DirectoryMsg, LiveMatch, MatchKind, MatchListing, MatchStatus,
    ServerInfo, matchmaker_addr_for, normalize_matchmaker_addr, session_addr_on,
};
pub use friends::{
    FriendEntry, FriendRequestView, FriendStatus, FriendStore, MAX_FRIEND_REQUESTS, MAX_FRIENDS, RequestOutcome,
};
pub use geoip::GeoIp;
pub use identity::{IdentityRecord, IdentityStore, LinkedDevice, PlayerIdentity};
pub use ladder::{
    DODGE_ELO_PENALTY, LADDER_FACTIONS, LadderChange, LadderEntry, LadderKey, LadderStanding, LadderStore,
    MAX_RANK_LEVEL, MatchHistory, MatchPlayer, MatchRecord, PlayerCard, Rated, RatedPlayer, TeamRecord, faction_is_allied,
    faction_label, normalize_faction, position_label, rank_from_elo, rank_title, team_win_probability,
};
/// `Name#1234`: the tag that tells players of one name apart.
pub use poz2_version::{
    discriminator_from_player_id, discriminator_from_pubkey, format_tag, player_id_from_pubkey, split_tag, tag_is_of,
    tell_apart,
};
pub use matchmaker::{DirectoryClient, MatchmakerConfig, MatchmakerServer, query_matches};
pub use metrics::ServerMetrics;
pub use draft::{
    DraftAction, DraftError, DraftMode, DraftOutcome, DraftPhase, DraftPlayer, DraftState,
    MAX_VETOES_PER_PLAYER, TeamSize, ranked_map_pool,
};
pub use elo::{ELO_K, ELO_START, EloChange, EloEntry, PrivateEloStore, default_data_dir};
pub use host::{DesyncEvent, HostEvent, NetHost};
pub use peer::{GamePeer, PeerConfig, PeerEvent};
pub use protocol::{
    ClientMsg, LobbySlot, MAX_FRAME_BYTES, MAX_PLAYER_TICK_BYTES, MatchLobbyConfig, ModSet, NetMessage, ResyncMsg, TuningMods,
    ServerMsg, SlotController, TickBundle, default_ai_level,
};
#[cfg(feature = "p2p")]
pub use p2p::{P2P_ALPN, P2P_CONNECT_TIMEOUT, P2pNetwork, P2pStats, P2pTunnelGuest, P2pTunnelHost};
pub use room_code::{ROOM_CODE_PREFIX, RoomCode, SERVER_ROOM_CODE_PREFIX, ServerRoomCode};
pub use reject::RejectKind;
pub use room_registry::{
    MAX_ROOM_TICKET_CHARS, ROOM_CODE_TTL, RoomCodeInput, RoomCodeLease, SHORT_ROOM_CODE_LEN, resolve_room_code,
};
pub use release_sync::{HostReleaseOffer, OfferTrust, local_release_offer};
pub use server::{GameServer, SessionWatch};
pub use session::{
    AutomatchPlan, BroadcastInfo, ConnId, OPENING_HOLD_MS, OPENING_WAIT_MS, Outbound, ReplayArchive, ReservedSeat,
    SPECTATOR_DELAY_TICKS, ServerEvent, ServerSeed, SessionConfig, SessionCore, SpectatorPolicy,
};
pub use session_hub::SessionHub;
pub use session_proto::{
    NetMsg, PauseVoteTally, ResumePoint, ResyncBase, ResyncReason, SeatStatus, SessionLobby,
    SessionPhase, SessionSeat, TELESTRATOR_MAX_POINTS, room_id_of, token_digest,
};
pub use sides::{ArmySides, MAX_LOADOUT_PICKS, MapSides, army_conflict, map_sides_swapped};
pub use start_countdown::START_COUNTDOWN_MS;
pub use stats_check::{RANKED_STATS_REFUSAL, ranked_stats_refusal, stats_agree, stats_are_non_standard, stats_conflict};

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::thread;
    use std::time::{Duration, Instant};

    use poz2_sim::{SimCommand, SquadRole};
    use serde::Serialize;

    use super::protocol::{FrameBuf, from_payload, to_payload, write_frame};
    use super::{
        ClientMsg, HostEvent, LobbySlot, MAX_FRAME_BYTES, MatchLobbyConfig, NetClient, NetHost,
        NetMessage, ServerMsg, SlotController, TickBundle,
    };

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn seat(player_id: u8, team: u8, faction: &str, controller: SlotController) -> LobbySlot {
        LobbySlot {
            player_id,
            team,
            faction_code: faction.to_string(),
            controller,
            ready: false,
            ai_level: super::protocol::default_ai_level(),
            client_version: String::new(),
            ai_persona: String::new(),
            commanders: Vec::new(),
            bulletins: Vec::new(),
        }
    }

    fn two_seat_lobby() -> MatchLobbyConfig {
        MatchLobbyConfig {
            match_id: 42,
            map_path: "data/maps/2p_stalingrad".to_string(),
            seed: 7,
            slots: vec![
                seat(1, 0, "soviet", SlotController::Empty),
                seat(2, 1, "german", SlotController::Empty),
            ],
            started: false,
            rules: poz2_sim::MatchRules::default(),
            host_release: None, active_mods: Vec::new(), mod_set_hash: String::new(), stats_hash: String::new(),
            start_picks: Vec::new(), map_sides_randomized: false, swap_map_sides: false, launch_countdown_ms: None, tuning_mods: Default::default(),
        }
    }

    fn three_seat_lobby() -> MatchLobbyConfig {
        let mut lobby = two_seat_lobby();
        lobby
            .slots
            .push(seat(3, 0, "british", SlotController::TacticalAi));
        lobby
    }

    fn state_hash(tick: u64) -> u64 {
        0xC0E2_0000_0000_0000 ^ tick.wrapping_mul(0x1000_0000_01B3)
    }

    fn json<T: Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).expect("serialize")
    }

    fn take_matching(
        buf: &mut Vec<ServerMsg>,
        pred: impl Fn(&ServerMsg) -> bool,
    ) -> Option<ServerMsg> {
        let index = buf.iter().position(pred)?;
        Some(buf.remove(index))
    }

    fn wait_take(
        client: &NetClient,
        buf: &mut Vec<ServerMsg>,
        pred: impl Fn(&ServerMsg) -> bool,
    ) -> ServerMsg {
        let start = Instant::now();
        loop {
            if let Some(msg) = take_matching(buf, &pred) {
                return msg;
            }
            if start.elapsed() > TIMEOUT {
                panic!("timed out waiting for server message; have {buf:#?}");
            }
            let more = client.poll_messages();
            if more.is_empty() {
                thread::sleep(Duration::from_millis(5));
            } else {
                buf.extend(more);
            }
        }
    }

    fn wait_lobby(host: &NetHost, pred: impl Fn(&MatchLobbyConfig) -> bool) -> MatchLobbyConfig {
        let start = Instant::now();
        loop {
            let lobby = host.lobby();
            if pred(&lobby) {
                return lobby;
            }
            if start.elapsed() > TIMEOUT {
                panic!("timed out waiting for lobby; last {lobby:#?}");
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_commands(host: &NetHost, ids: &[u8]) {
        let mut need: BTreeSet<u8> = ids.iter().copied().collect();
        let start = Instant::now();
        let mut seen = Vec::new();
        while start.elapsed() < TIMEOUT {
            for event in host.poll_events() {
                if let HostEvent::CommandsQueued { player_id, .. } = &event {
                    need.remove(player_id);
                }
                seen.push(event);
            }
            if need.is_empty() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for commands from {need:?}; events {seen:#?}");
    }

    fn wait_disconnect(host: &NetHost, player_id: u8) {
        let start = Instant::now();
        let mut seen = Vec::new();
        while start.elapsed() < TIMEOUT {
            for event in host.poll_events() {
                if matches!(
                    &event,
                    HostEvent::PlayerDisconnected { player_id: id, .. } if *id == player_id
                ) {
                    return;
                }
                seen.push(event);
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for disconnect of {player_id}; events {seen:#?}");
    }

    fn welcome(msg: ServerMsg) -> (u8, String, MatchLobbyConfig) {
        match msg {
            ServerMsg::Welcome {
                assigned_player_id,
                rejoin_token,
                lobby,
            } => (assigned_player_id, rejoin_token, lobby),
            other => panic!("expected Welcome, got {other:?}"),
        }
    }

    fn wait_tick(client: &NetClient, buf: &mut Vec<ServerMsg>, tick: u64) -> TickBundle {
        let msg = wait_take(
            client,
            buf,
            |m| matches!(m, ServerMsg::TickAdvance(bundle) if bundle.tick == tick),
        );
        match msg {
            ServerMsg::TickAdvance(bundle) => bundle,
            other => panic!("expected tick {tick}, got {other:?}"),
        }
    }

    /// BUG-028 and BUG-056: a plain LAN host's CPU skill levels and match rules reach a
    /// connected client before and with the match start.
    #[test]
    fn lan_host_sends_cpu_levels_and_match_rules_to_clients() -> anyhow::Result<()> {
        // Older peers send no level: the seat reads the default.
        let mut old = json(&seat(3, 0, "soviet", SlotController::TacticalAi));
        old.as_object_mut().unwrap().remove("ai_level");
        let old: LobbySlot = serde_json::from_value(old)?;
        assert_eq!(old.ai_level, poz2_sim::AiLevel::DEFAULT);

        let host = NetHost::bind("127.0.0.1:0", three_seat_lobby())?;
        let addr = host.local_addr()?.to_string();
        let alice = NetClient::connect(&addr, "Alice", None)?;
        let mut msgs = Vec::new();
        let (_, _, lobby) = welcome(wait_take(&alice, &mut msgs, |m| matches!(m, ServerMsg::Welcome { .. })));
        assert_eq!(lobby.slots[2].ai_level, 10);
        let _ = host.poll_events();

        host.set_ai_level(2, 17);
        host.set_ai_level(2, 17); // unchanged: no second update
        host.set_ai_level(9, 3); // no such seat
        let updated = wait_take(&alice, &mut msgs, |m| {
            matches!(m, ServerMsg::LobbyUpdated { lobby } if lobby.slots[2].ai_level == 17)
        });
        assert!(matches!(updated, ServerMsg::LobbyUpdated { .. }));
        host.set_ai_level(2, 99);
        assert_eq!(host.lobby().slots[2].ai_level, poz2_sim::AiLevel::MAX, "clamped");

        let rules = poz2_sim::MatchRules {
            allow_resource_transfer: true,
            resource_transfer_tax_pct: 37,
            allow_unit_transfer: true,
            team_start_pick: true,
            team_start_assignments: vec![(0, 1), (2, 0)],
            ..poz2_sim::MatchRules::default()
        };
        host.set_rules(rules.clone());
        // Milestone 86: before the start a client sees only its own team's start picks.
        let own_team = poz2_sim::MatchRules { team_start_assignments: vec![(0, 1)], ..rules.clone() };
        wait_take(&alice, &mut msgs, |m| {
            matches!(m, ServerMsg::LobbyUpdated { lobby } if lobby.rules == own_team)
        });
        host.start_match().expect("same build");
        let start = wait_take(&alice, &mut msgs, |m| matches!(m, ServerMsg::MatchStarted { .. }));
        match start {
            ServerMsg::MatchStarted { lobby } => {
                assert_eq!(lobby.rules, rules);
                assert_eq!(lobby.slots[2].ai_level, poz2_sim::AiLevel::MAX);
            }
            other => panic!("{other:?}"),
        }
        Ok(())
    }

    #[test]
    fn frame_prefix_roundtrip_and_cap() {
        let first = NetMessage::Client(ClientMsg::Ping { seq: 9 });
        let second = NetMessage::Client(ClientMsg::Chat {
            text: "hold the bridge".to_string(),
            team_only: false,
        });
        let first_payload = to_payload(&first).unwrap();
        let second_payload = to_payload(&second).unwrap();
        let mut raw = Vec::new();
        write_frame(&mut raw, &first_payload).unwrap();
        write_frame(&mut raw, &second_payload).unwrap();
        assert_eq!(&raw[..4], &(first_payload.len() as u32).to_be_bytes());

        let mut dec = FrameBuf::new();
        let mut got = Vec::new();
        for byte in &raw {
            dec.push(&[*byte]);
            while let Some(frame) = dec.pop().unwrap() {
                got.push(from_payload(&frame).unwrap());
            }
        }
        assert!(matches!(
            &got[0],
            NetMessage::Client(ClientMsg::Ping { seq: 9 })
        ));
        assert!(matches!(
            &got[1],
            NetMessage::Client(ClientMsg::Chat { text, .. }) if text == "hold the bridge"
        ));

        let mut oversize = FrameBuf::new();
        let declared = (MAX_FRAME_BYTES as u32).saturating_add(1);
        oversize.push(&declared.to_be_bytes());
        assert!(oversize.pop().is_err());
    }

    #[test]
    fn two_clients_ready_up_and_start() -> anyhow::Result<()> {
        let host = NetHost::bind("127.0.0.1:0", two_seat_lobby())?;
        let addr = host.local_addr()?.to_string();
        let alice = NetClient::connect(&addr, "Alice", None)?;
        let mut alice_msgs = Vec::new();
        let (alice_id, alice_token, alice_lobby) =
            welcome(wait_take(&alice, &mut alice_msgs, |m| {
                matches!(m, ServerMsg::Welcome { .. })
            }));
        assert_eq!(alice_id, 1);
        assert!(alice_token.starts_with("p1-"));
        assert_eq!(alice_lobby.match_id, 42);
        assert_eq!(alice_lobby.seed, 7);

        let bob = NetClient::connect(&addr, "Bob", None)?;
        let mut bob_msgs = Vec::new();
        let (bob_id, bob_token, _) = welcome(wait_take(&bob, &mut bob_msgs, |m| {
            matches!(m, ServerMsg::Welcome { .. })
        }));
        assert_eq!(bob_id, 2);
        assert!(bob_token.starts_with("p2-"));
        assert_ne!(alice_token, bob_token);

        alice.send(ClientMsg::Ping { seq: 7 })?;
        let pong = wait_take(&alice, &mut alice_msgs, |m| {
            matches!(m, ServerMsg::Pong { seq: 7 })
        });
        assert!(matches!(pong, ServerMsg::Pong { seq: 7 }));

        alice.send(ClientMsg::UpdateSlot {
            player_id: alice_id,
            faction_code: Some("aef".to_string()),
            team: Some(0),
            ready: Some(true),
        })?;
        bob.send(ClientMsg::UpdateSlot {
            player_id: bob_id,
            faction_code: Some("west_german".to_string()),
            team: Some(1),
            ready: Some(true),
        })?;
        let lobby = wait_lobby(&host, |lobby| lobby.slots.iter().all(|slot| slot.ready));
        assert_eq!(lobby.slots[0].faction_code, "aef");
        assert_eq!(lobby.slots[1].faction_code, "west_german");
        assert!(matches!(
            &lobby.slots[0].controller,
            SlotController::Human { name, connected: true } if name == "Alice"
        ));
        assert!(matches!(
            &lobby.slots[1].controller,
            SlotController::Human { name, connected: true } if name == "Bob"
        ));

        alice.send(ClientMsg::Chat {
            text: "gl hf".to_string(),
            team_only: false,
        })?;
        let chat = wait_take(&bob, &mut bob_msgs, |m| matches!(m, ServerMsg::Chat { .. }));
        assert!(matches!(
            chat,
            ServerMsg::Chat { sender, text, .. } if sender == "Alice" && text == "gl hf"
        ));

        host.start_match().expect("same build");
        assert!(host.lobby().started);
        let alice_start = wait_take(&alice, &mut alice_msgs, |m| {
            matches!(m, ServerMsg::MatchStarted { .. })
        });
        let bob_start = wait_take(&bob, &mut bob_msgs, |m| {
            matches!(m, ServerMsg::MatchStarted { .. })
        });
        match (alice_start, bob_start) {
            (ServerMsg::MatchStarted { lobby: left }, ServerMsg::MatchStarted { lobby: right }) => {
                assert!(left.started);
                assert_eq!(left, right);
                assert_eq!(left.slots[0].faction_code, "aef");
                assert_eq!(left.slots[1].faction_code, "west_german");
            }
            other => panic!("expected MatchStarted on both clients, got {other:?}"),
        }
        assert!(alice.is_connected());
        assert!(bob.is_connected());
        Ok(())
    }

    #[test]
    fn ten_ticks_broadcast_identical_bundles() -> anyhow::Result<()> {
        let host = NetHost::bind("127.0.0.1:0", three_seat_lobby())?;
        let addr = host.local_addr()?.to_string();
        let alice = NetClient::connect(&addr, "Alice", None)?;
        let mut alice_msgs = Vec::new();
        let (alice_id, _, _) = welcome(wait_take(&alice, &mut alice_msgs, |m| {
            matches!(m, ServerMsg::Welcome { .. })
        }));
        let bob = NetClient::connect(&addr, "Bob", None)?;
        let mut bob_msgs = Vec::new();
        let (bob_id, _, _) = welcome(wait_take(&bob, &mut bob_msgs, |m| {
            matches!(m, ServerMsg::Welcome { .. })
        }));
        assert!(alice_id < bob_id);
        host.start_match().expect("same build");
        let _ = wait_take(&alice, &mut alice_msgs, |m| {
            matches!(m, ServerMsg::MatchStarted { .. })
        });
        let _ = wait_take(&bob, &mut bob_msgs, |m| {
            matches!(m, ServerMsg::MatchStarted { .. })
        });

        for tick in 1u64..=10 {
            // Sealed ids are sim players: seats 1, 2 and 3 play as 0, 1 and 2.
            host.submit_local_commands(2, vec![SimCommand::Retreat { squad_id: 7 }]);
            // Submit the higher player id first. The sealed bundle must still be sorted.
            bob.send_commands(
                bob_id,
                vec![SimCommand::Produce {
                    role: SquadRole::LineInfantry,
                }],
            )?;
            alice.send_commands(
                alice_id,
                vec![SimCommand::Stop {
                    squad_id: tick as u32,
                }],
            )?;
            wait_commands(&host, &[0, 1, 2]);
            let sealed = host.seal_and_broadcast_tick(tick, Some(state_hash(tick)));
            let ids: Vec<u8> = sealed.player_commands.iter().map(|(id, _)| *id).collect();
            assert_eq!(ids, vec![0, 1, 2]);
            assert_eq!(
                json(&sealed.player_commands[0].1[0]),
                json(&SimCommand::Stop {
                    squad_id: tick as u32
                })
            );
            assert_eq!(
                json(&sealed.player_commands[1].1[0]),
                json(&SimCommand::Produce {
                    role: SquadRole::LineInfantry
                })
            );
            assert_eq!(
                json(&sealed.player_commands[2].1[0]),
                json(&SimCommand::Retreat { squad_id: 7 })
            );

            let alice_tick = wait_tick(&alice, &mut alice_msgs, tick);
            let bob_tick = wait_tick(&bob, &mut bob_msgs, tick);
            assert_eq!(json(&sealed), json(&alice_tick));
            assert_eq!(json(&sealed), json(&bob_tick));
        }
        Ok(())
    }

    #[test]
    fn mid_match_rejoin_replays_history_then_live_ticks() -> anyhow::Result<()> {
        let host = NetHost::bind("127.0.0.1:0", two_seat_lobby())?;
        let addr = host.local_addr()?.to_string();
        let alice = NetClient::connect(&addr, "Alice", None)?;
        let mut alice_msgs = Vec::new();
        let (alice_id, _, _) = welcome(wait_take(&alice, &mut alice_msgs, |m| {
            matches!(m, ServerMsg::Welcome { .. })
        }));
        let bob = NetClient::connect(&addr, "Bob", None)?;
        let mut bob_msgs = Vec::new();
        let (bob_id, bob_token, _) = welcome(wait_take(&bob, &mut bob_msgs, |m| {
            matches!(m, ServerMsg::Welcome { .. })
        }));
        assert!(alice_id < bob_id);
        host.start_match().expect("same build");
        let _ = wait_take(&alice, &mut alice_msgs, |m| {
            matches!(m, ServerMsg::MatchStarted { .. })
        });
        let _ = wait_take(&bob, &mut bob_msgs, |m| {
            matches!(m, ServerMsg::MatchStarted { .. })
        });

        for tick in 1u64..=5 {
            alice.send_commands(
                alice_id,
                vec![SimCommand::Stop {
                    squad_id: tick as u32,
                }],
            )?;
            bob.send_commands(
                bob_id,
                vec![SimCommand::Stop {
                    squad_id: 1000 + tick as u32,
                }],
            )?;
            wait_commands(&host, &[0, 1]);
            let sealed = host.seal_and_broadcast_tick(tick, Some(state_hash(tick)));
            let alice_tick = wait_tick(&alice, &mut alice_msgs, tick);
            let bob_tick = wait_tick(&bob, &mut bob_msgs, tick);
            assert_eq!(json(&sealed), json(&alice_tick));
            assert_eq!(json(&sealed), json(&bob_tick));
        }

        drop(bob);
        wait_disconnect(&host, bob_id);
        assert!(matches!(
            host.lobby().slots.iter().find(|slot| slot.player_id == bob_id).map(|slot| &slot.controller),
            Some(SlotController::Human { name, connected: false }) if name == "Bob"
        ));
        let status = wait_take(
            &alice,
            &mut alice_msgs,
            |m| matches!(m, ServerMsg::PlayerStatus { player_id, connected: false, .. } if *player_id == bob_id),
        );
        assert!(matches!(
            status,
            ServerMsg::PlayerStatus { name, connected: false, .. } if name == "Bob"
        ));

        for tick in 6u64..=12 {
            alice.send_commands(
                alice_id,
                vec![SimCommand::Stop {
                    squad_id: tick as u32,
                }],
            )?;
            wait_commands(&host, &[0]);
            let sealed = host.seal_and_broadcast_tick(tick, Some(state_hash(tick)));
            let alice_tick = wait_tick(&alice, &mut alice_msgs, tick);
            assert_eq!(json(&sealed), json(&alice_tick));
            assert_eq!(sealed.player_commands.len(), 1);
            assert_eq!(sealed.player_commands[0].0, 0);
        }

        let bob = NetClient::connect(&addr, "Bob", Some(bob_token.clone()))?;
        let mut rejoined = Vec::new();
        let catchup = wait_take(&bob, &mut rejoined, |m| {
            matches!(m, ServerMsg::RejoinCatchup { .. })
        });
        let ServerMsg::RejoinCatchup {
            assigned_player_id,
            rejoin_token,
            lobby,
            current_tick,
            expected_state_hash,
            history,
        } = catchup
        else {
            panic!("expected RejoinCatchup");
        };
        assert_eq!(assigned_player_id, bob_id);
        assert_eq!(rejoin_token, bob_token);
        assert!(lobby.started);
        assert_eq!(current_tick, 12);
        assert_eq!(expected_state_hash, Some(state_hash(12)));
        assert_eq!(history.len(), 12);
        assert!(matches!(
            lobby
                .slots
                .iter()
                .find(|slot| slot.player_id == bob_id)
                .map(|slot| &slot.controller),
            Some(SlotController::Human {
                connected: true,
                ..
            })
        ));
        for (index, bundle) in history.iter().enumerate() {
            let tick = (index as u64) + 1;
            assert_eq!(bundle.tick, tick);
            assert_eq!(bundle.host_state_hash, Some(state_hash(tick)));
            let ids: Vec<u8> = bundle.player_commands.iter().map(|(id, _)| *id).collect();
            if tick <= 5 {
                assert_eq!(ids, vec![0, 1]);
                assert_eq!(
                    json(&bundle.player_commands[1].1[0]),
                    json(&SimCommand::Stop {
                        squad_id: 1000 + tick as u32
                    })
                );
            } else {
                assert_eq!(ids, vec![0]);
            }
            assert_eq!(
                json(&bundle.player_commands[0].1[0]),
                json(&SimCommand::Stop {
                    squad_id: tick as u32
                })
            );
        }
        assert!(history.iter().all(|bundle| bundle.tick <= 12));

        for tick in 13u64..=14 {
            alice.send_commands(
                alice_id,
                vec![SimCommand::Stop {
                    squad_id: tick as u32,
                }],
            )?;
            bob.send_commands(
                bob_id,
                vec![SimCommand::Produce {
                    role: SquadRole::MachineGun,
                }],
            )?;
            wait_commands(&host, &[0, 1]);
            let sealed = host.seal_and_broadcast_tick(tick, Some(state_hash(tick)));
            let alice_tick = wait_tick(&alice, &mut alice_msgs, tick);
            let bob_tick = wait_tick(&bob, &mut rejoined, tick);
            assert_eq!(json(&sealed), json(&alice_tick));
            assert_eq!(json(&sealed), json(&bob_tick));
            assert_eq!(bob_tick.player_commands.len(), 2);
            assert!(bob_tick.tick > 12);
        }
        assert!(bob.is_connected());
        Ok(())
    }
}
