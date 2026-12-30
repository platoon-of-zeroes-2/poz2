# poz2-net

Multiplayer for POZ2. Two layers live here:

* **Lobby protocol** (`NetHost`, `NetClient`): the original host-authoritative lobby and
  full-history rejoin the renderer uses today.
* **Milestone 40 sessions** (`GameServer`, `GamePeer`, `SessionCore`): 2v2 / 3v3 / 4v4 with
  spectators, a headless dedicated server, a client-hosted fallback, reconnect tokens,
  AI takeover and snapshot handback, self-healing desync recovery, live host failover,
  the ranked-rotation draft and private Elo.

Both use the same frame: a 4-byte big-endian length, then one JSON `NetMessage`
(16 MiB cap). Session frames are `NetMessage::Session(NetMsg)`.

## How a session works

* **Lockstep relay.** Peers send `Commands`; the server seals one `Tick` bundle per tick
  (8 Hz by default) with every player's commands in player-id order, and keeps the bundles
  for catch-up and replays. The server never runs the simulation, so it needs no game data
  and no GPU.
* **Hash checks.** Every 8 ticks each peer reports `StateHash { tick, hash }`. When all
  in-sync players reported a tick, the majority hash wins (a tie goes to the group with the
  lowest player id). A peer that disagrees gets `DesyncDetected`, the server asks a healthy
  peer for a snapshot (`SnapshotRequest` / `SnapshotOffer`) and sends the peer
  `ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up }`. Everybody gets
  `DesyncAlert { tick, players, names }` and the match pauses (`TacticalPause`) until
  `DesyncResolved`, for a minute at most: whoever has not loaded the world by then is let go and
  may reconnect. A player may ask for a fresh world at any time (`RequestResync`).
* **Reconnect.** `Welcome` carries a `reconnect_token: u64`. If a player's stream drops, the
  seat goes `Disconnected`; after the grace window (5 s) the server seals
  `SimCommand::SetAiTakeover { enabled: true }` for that player, so every sim hands the army
  to the AI at the same tick. When the player returns with the token, they get a
  snapshot plus the buffered ticks, acknowledge with `ResyncAck`, and the server seals
  `SetAiTakeover { enabled: false }` to hand the army back.
* **Failover.** Peers that pass `failover_listen` reserve a port at join time and appear in
  `FailoverRoster` (lowest player id first). If the host dies mid-match, every peer tries
  the old host once, then the roster in order. The first candidate promotes itself: it
  starts a `GameServer` on its reserved port, seeded with its own world, tick and history,
  and the others reconnect to it with their tokens. Tokens are checked against digests
  the old host broadcast, so the new host never needs the tokens themselves. In
  client-host mode the hosting seat is never a candidate, and its army goes to the AI.
* **Snapshots are opaque bytes.** The game serializes its `SimWorld` and hashes it; this
  crate only moves the bytes (base64 in the JSON frame).

Tick meaning: tick 0 is the fresh world; after applying bundle `t` the world is "at tick
`t`". Hashes, snapshots and resyncs for tick `t` all describe that state, and `catch_up`
holds the bundles after `t`.

## Refusals and rejoining

A host never leaves a connection open that it did not let in. It sends one `Error { message }`
and closes the line. The message is plain text in the shape every build has had, so a client on
another build can read it; `RejectKind::of(message)` sorts it (`VersionMismatch`, `Full`,
`BadToken`, `Superseded`, `Closed` and so on) and `RejectKind::is_final()` says whether trying
again by itself is pointless.

* **LAN and P2P** (`NetClient`): an open socket is not a joined room, least of all through a P2P
  tunnel, which takes the connection before it has reached the host. `has_joined()` is true once
  the host let the player in. When the line closes without a word, or nobody answers for 20
  seconds, the client puts an `Error` of its own into `poll_messages()`. `close_reason()` keeps
  the last words. `NetClient` never reconnects by itself.
* **Sessions** (`GamePeer`): the peer comes back by itself after a broken line, but stops with
  `Disconnected { reason }` when the host answered with a final refusal, or after five returns
  that did not last.
* **One connection per player.** A newer connection with the same token takes the seat, and the
  older one is told `replaced: ...`, which is final. Without that word the two pushed each other
  out for ever.
* **Pings** come from the network thread, so a game that is busy loading or replaying is not
  taken for dead. A game that stops polling for three minutes is.
* A catch-up is cut into frames of 8 MiB at most. A LAN match with more than 48 MiB of orders
  cannot be rejoined, and the player is told.

## Desyncs on a LAN or P2P host

The host's world is the right one. `TickBundle::host_state_hash` is its hash before the tick's
orders, and the guest's game answers each with `NetClient::report_state_hash(tick, own_hash)`.

1. The first hash that differs: every guest gets `ResyncMsg::DesyncAlert { tick, players, names }`
   (`NetClient::poll_resync`) and the hosting game `DesyncEvent::Detected`
   (`NetHost::poll_desync_events`). The hosting game seals no tick while
   `NetHost::is_desync_paused()`.
2. `DesyncEvent::SnapshotWanted`: the hosting game calls
   `NetHost::provide_resync_snapshot(tick, hash, bytes)` with its present world.
3. The guest calls `NetClient::request_resync()`, gets `ResyncMsg::ResyncSnapshot`, drops its world
   and the ticks it has waiting, loads the new one, calls `ack_resync(tick, hash)` and plays
   `catch_up`.
4. When nobody is out of step any more: `ResyncMsg::DesyncResolved` and
   `DesyncEvent::Resolved`. The match goes on.

`NetClient::rejoin()` joins the same seat again from scratch, with nothing to type, and
`NetHost::drop_desynced_players()` goes on without a guest who cannot be helped.

Lockstep needs the same arithmetic on every machine. The sine of the system's maths library is not
the same on Linux and Windows, so `poz2-sim` and `poz2-map` use `poz2_map::portable_math`, and
their `clippy.toml` forbids the system's.

## Seats, sides and starts

Both lobbies follow the same rules. The left column is `ClientMsg` (LAN, P2P), the right one
`NetMsg` (sessions).

| Who | LAN and P2P | Session |
| --- | --- | --- |
| Player chooses their own army | `UpdateSlot { faction_code }` | `SetLoadout { faction_code }` |
| Player changes teams | `SwitchTeam` | `SwitchTeam { player_id: None }` |
| Host moves any player | `NetHost::move_seat(player_id)` | `SwitchTeam { player_id }` |
| Claim or free a start | `ClaimStartSpot { spot_index }`, `NetHost::claim_start_spot` | `ClaimStartSpot { spot_index }` |
| Commanders and bulletins, three each | `SetLoadout`, `NetHost::set_loadout` | `SetLoadout` |
| Side of the map | `NetHost::set_map_sides` | `SetMapSides { sides }` (lobby host) |
| Map | `NetHost::set_map` | `SetMap { map }` (lobby host) |
| AI, open and closed seats | `NetHost::update_slot` | `SetSeatAi { player_id, difficulty, faction, closed }` (lobby host) |
| Number of seats | with the map | `SetTeamSize { size }` (lobby host) |

* **Switching** goes into an open seat of the other team, or in exchange with a CPU player. The
  player keeps id and token, loses the claimed start, and gets an army of the new side if theirs
  is on the other one.
* **Allies against Axis.** A match with both sides on one team, or one side on both, does not
  start, and everybody is told why. Automatch checks its own pairs.
* **Ready** is for the others to see. The host starts without waiting for it (`ForceStart`,
  `NetHost::begin_start`).
* **The lobby host** of a session is the first player in it, and stays it for as long as they are
  seated, whoever takes a seat later. When they leave, the lowest seat takes over. A host whose line
  breaks in a match is host again when they come back.
* **A session's lobby has a map from the start**, one of the ranked maps of its size, until its
  host names another by its scenario stem. The server knows no maps: a client that does not have
  the one named says so and never plays another. A draft picks its own map; called off, it gives
  the old one back.
* **Only for the same build.** `SetMap`, `SetSeatAi`, `SetTeamSize` and `SetListed` are new in
  v0.96.2, and an older server hangs up on a message it does not know. Send them only if
  `SessionLobby::same_build` says yes.
* **Starts** have one owner each. A team mate's claim stands; claiming one's own again frees it.
  Leaving, switching teams, another map and other map sides free it too. A LAN host shows the
  claims in `MatchLobbyConfig::start_picks` and turns them into
  `rules.team_start_assignments` when the match starts.
* **Map sides.** `MapSides::Random` flips a coin from the lobby's `seed` (LAN) or `session_id`
  (session). Everybody sees the result in the lobby, as `swap_map_sides` or `sides_swapped`.
  `poz2-server --map-sides random|standard|swapped` sets it for new lobbies, and `random` is
  the default there.
* **Who is the Allies.** Until somebody picks an army, `ArmySides` says which team is the Allies:
  `Random` flips a second coin from the `session_id`, independent of the map's. The seats'
  `faction_code` shows the result. `poz2-server --army-sides random|allies-first|axis-first` sets
  it for new lobbies, and `random` is the default there. Anybody can still pick an army of either
  side; the others fit in.
* **Team Pick is on in a new lobby** (`MatchRules::lobby_default`). `MatchRules::default()` stays
  the classic rules, as older replays and payloads without the field mean them.
* **Secrets.** Every change goes to everybody in the room at once, but each player gets their own
  view: until the start, the other team's armies, loadouts and claimed starts are left out. A
  hosting game shows its player `NetHost::lobby_for(player_id)`.

## Draft and match flow

* `StartDraft { mode }` (lobby host, full lobby) opens a draft over the retail ranked pool
  for the lobby size (15 maps for 2v2, 16 for 3v3, 13 for 4v4).
* `RollUntilReady`: Elo-balanced teams (random when nobody has a rating) and a map nobody
  vetoed. Each player may veto up to 3 maps. Anyone may `ReRoll`. The lobby host may `Swap`
  any two players across teams at any time. Everyone `Ready` launches the match.
* `CaptainsDraft`: the two highest-rated players captain, and the weaker captain picks first.
  Picks snake `1-1` (2v2), `1-2-1` (3v3), `1-2-2-1` (4v4). Then the captains strike maps in
  turn until one is left. Host swaps stay allowed until launch.
* `TacticalPause`: the lobby host pauses or unpauses at once; anyone else needs a majority.
* `ReportResult`: a majority of players agreeing on the winner finishes the match. The
  K = 24 team-Elo update is written to `elo.json`, and each player gets only their own
  rating (`PrivateEloStore`). The public board lists only players who sent
  `SetEloVisibility { public: true }`.
* `RequestRematch { swap_sides }`: same seats, teams, factions, commanders and bulletins.
  `swap_sides` flips the start positions. A ready check follows.
* Spectators (`Hello { spectator: true }`) get a snapshot, then ticks. `SpectatorPolicy` says who
  may watch: `Delayed2m` (the default: behind by `SessionConfig::spectator_delay_ticks`, two
  minutes unless the server says otherwise), `Live` (no delay) or `Disabled`. The lobby host sets
  it before the start with `SetSpectatorPolicy`, and the players are told with the same message.
  Under `Disabled` spectators are refused with "Spectating is disabled for this match." and the
  match has no `MatchListing::live`. The LAN and P2P lobby has no spectators.
* `Chat { text, team_only }`: a team line reaches the players of the sender's team and nobody
  else, in every phase; spectators only have the chat for everybody. Lines are stripped of
  control characters and cut at 240 characters. More than five in five seconds are dropped,
  and only the sender is told. The LAN lobby host does the same.

## Dedicated Linux server (systemd)

`poz2-server` is a ~3 MB static binary that idles at ~4 MB of RAM and needs no GPU. Any
minimal Linux VM or container (1 core, 256 MB RAM, 2 GB disk) is plenty.

Build it on any Linux box:

```sh
cargo build --release --bin poz2-server
# target/release/poz2-server
```

Install and enable the systemd unit:

```sh
sudo useradd --system --home /var/lib/poz2 --shell /usr/sbin/nologin poz2
sudo install -m 0755 target/release/poz2-server /usr/local/bin/poz2-server
sudo install -m 0644 crates/poz2-net/deploy/poz2-server.service /etc/systemd/system/poz2-server.service
sudo systemctl daemon-reload
sudo systemctl enable --now poz2-server
sudo journalctl -u poz2-server -f
```

Change `--mode` in the unit for 3v3 or 4v4 lobbies. Other flags: `--grace-secs`
(default 5), `--tick-hz` (default 8), `--hash-interval` (default 8), `--max-spectators`
(default 8). The data directory holds `elo.json` and, with `--save-replays`, one
`replays/<session>-<match>.json` per finished match.

Every player dials out to the server, so players need no port forwarding. The server has
to be reachable on TCP 7777 and 7778: on a shared VPN such as Tailscale or WireGuard that is
automatic; otherwise forward those two ports to the container. Host failover dials peers
directly, so it works where peers can reach each other (same LAN or the same VPN).

Every match of the server is a room on the session port (`SessionHub`). The first frame of a
connection says which one it is for: `Hello { room_id }`, the id the match list and `MatchFound`
give. Somebody who names none gets the first custom lobby with a free seat, or the custom match
that is being played if they come to watch. A room that is over answers "room closed".

The custom lobbies look after themselves (`CustomRooms`): one is always free, and as soon as
somebody sits in it the next one opens, up to `--custom-rooms` (16). When every player has left a
running or finished match, its room waits for the grace window, archives the replay (with
`--save-replays`) and closes; a lobby closes as soon as it is empty.

The host of a custom lobby takes it off the match list, and puts it back, with `SetListed`;
everybody inside stays. An unlisted room is reached by its id only: `ServerRoomCode` (`POZ2S-...`)
holds the server's address and that id.

A match opens for everybody at once. No tick is sealed until every player on the server's build has
said `WorldReady` (after 15 seconds the server stops waiting), and then `OpeningCount { ms }` counts
three seconds down. Older clients neither send nor get these; a match of older clients only starts
at once, as before.

Whoever has sent nothing for two minutes outside a running match (`SessionConfig::idle_silence_ms`)
is let go, spectators included, so a machine that lost its power does not hold a room for ever. The
client pings every second, also while it loads. In a running match the limit is 20 seconds.

There are limits for one address of the internet, so that one stranger finds it hard to use the
server up (several addresses together still can):

| What | Flag (`0` = no limit) | Default |
| --- | --- | --- |
| Custom rooms with nobody else in them | `--custom-rooms-per-address` | half of `--custom-rooms` |
| Matchmaker connections | `--connections-per-address` | 256 |
| Unfinished automatches with nobody else in them, those against the AI included | `--matches-per-address` | 64 |
| New player keys an hour (a refused name costs nothing) | `--new-players-per-address` | 200 |
| Session connections that have not said hello | none | 32 |

Addresses of the local network are not counted, as behind a tunnel on the same host or network
everybody has the same one. A relay with a public address in front of the server is counted: set the
four flags to 0 there. A connection that asks for too much is read more slowly (`src/crowd.rs`);
nothing it sends is lost.

## Matchmaker, match browser and automatch (Milestone 78)

`poz2-server` also runs a matchmaker, on the session port plus one by default (TCP 7778
beside 7777; `--matchmaker-bind <addr>` moves it, `--matchmaker-bind off` turns it off).
Forward or expose that port too. It speaks the same length-prefixed JSON frames
(`NetMessage::Directory`):

* **Match list** (`ListMatches`): room id, title (`--title`), host, map, mode, seats
  filled/max, build version, and Open / Full / In-Game status for the custom
  lobbies and every live automatch. The client's *Browse Matches* modal asks the server in its
  address box and every server of an optional community directory, measures ping, greys out
  other builds and joins with one click.
* **Automatch** (`QueueAutomatch { name, mode, faction, vetoes, client_version }`): 1v1 to
  4v4, one army (Soviet, Wehrmacht, USF, OKW, British) and up to three map vetoes. The queue
  pairs by Elo (a window of 150 that widens 10 a second up to 800), Allies against Axis,
  same build only, and picks a ranked map nobody vetoed. `--mirror-after-secs N` lets a
  player who waited N seconds face their own side. A match opens its own session with the seats
  reserved for the matched players: a room on the session port, or on a port of its own with
  `--session-ports LOW-HIGH`.
* **More to say about a search** (`SearchAutomatchWith`, `PartySearchWith`): `SearchOptions` adds
  `mode_vetoes`, up to three maps for each queue (a queue without an entry goes by the older
  `vetoes`), and `allow_spectators`. Vetoes are soft: when they cover the whole pool, one of the
  least vetoed maps is played. One player who does not allow spectators is enough to run the match
  under `SpectatorPolicy::Disabled`; a party goes by its leader's options.
  `DirectoryMsg::search_with` picks the oldest message that says all of it.
* **The room.** Matched players first meet in their session's lobby
  (`SessionLobby::is_automatch`) for 30 seconds (`--automatch-countdown-secs N`; 0 starts as
  soon as all have joined). They talk, see each other's `PlayerCard` and pick starts
  (`ClaimStartSpot`). The match starts once everyone is there and either all are ready or
  `automatch_countdown_ms` has run out. A player without a start by then gets the lowest one the
  team has left, and `rules.team_start_assignments` of `MatchStart` names everybody's. Whoever leaves the room, or does not come within a
  minute, calls the match off and loses 15 Elo (never below 100). There is no other penalty
  and no waiting time for anybody. The others get `MatchAborted { priority_requeue: true }`
  and are back at the front of the queue, a party only as a whole; those who cannot be put
  back at once come first when they next search within ten minutes. When nobody at all reached the
  room, the port was most likely shut: nobody pays, nobody is searching again by themselves, and the
  server's log names the port.
* **Against the AI** (`QueueAutomatch { vs_ai: true, ai_difficulty, .. }`, or `PartyQueueAi`
  for a party): players of one side who want the same level form team 0, the AI is team 1. It
  starts when the team is full, after `--vs-ai-fill-secs` (20), or on `LaunchVsAi`; the AI
  takes the empty places. No ladder row changes and leaving costs nothing. AI seats carry
  `SessionSeat::ai_difficulty`; the lowest connected seat runs them, as it does dropped
  players' armies.
* **Identity.** The server sends every connection an `AuthChallenge`. A client with a key
  (`PlayerIdentity`, `player_identity.key`, Ed25519) signs it with
  `DirectoryClient::answer_challenge` and waits for `AuthResult` before it queues. The name is
  then theirs, in any spelling: nobody without the key can queue or join a party under it.
  `Commander`, the game's default name, cannot be registered and belongs to nobody.
  Clients without a key still play, unverified, under any free name. A verified player sends
  the key in the session `Hello` too (`PeerConfig::pubkey_hex`); their seat is held for it.
  The book is `<data-dir>/identities.json` (`poz2.identities.v1`). `poz2-web` writes it as
  well, and the server takes changes in while it runs.
* **Friends** (`AddFriend`, `RespondFriendRequest`, `RemoveFriend`, `QueryFriends`): for verified
  players only, by key, in `<data-dir>/friends.json` (`poz2.friends.v1`). At most 200 friends and
  50 open requests to one player. Asking twice changes nothing, and two players who ask each other
  are friends. `FriendsList` answers every change; `FriendRequestReceived` and `FriendPresence`
  (`Offline`, `InMenu`, `InQueue`, `InMatch`) come by themselves, the latter within about a second.
  `InMatch` covers this server's automatches and its custom room.
* **Direct messages** (`SendDirectMessage`, `QueryDirectMessages`, `MarkDirectMessagesRead`): between
  friends only, one line of at most 400 characters, five messages in ten seconds for each player.
  Control characters go, line breaks become spaces, and what is empty or too long is refused. A
  `DirectMessage` reaches every connection of both players at once, the sender's as the
  confirmation; a refusal is a `DirectMessageRefused` with a reason and the message's `tag`. When a
  player signs in, a `DirectMessages` with the latest ten of every friend (200 in all) and the unread count comes
  by itself, which also tells a client that the server knows direct messages: older ones hang up.
  `<data-dir>/direct_messages.json` (`poz2.direct-messages.v1`, readable by the server's user only)
  keeps the last 50 of two friends and 10,000 in all, where whoever wrote most loses their oldest
  first. It is saved about a second after a change, so a restart of the service can lose that second.
  The messages are not encrypted: whoever runs the server can read them. Removing a friend deletes
  them.
* **Party invitations** (`InviteToParty`): to any verified player who is online, friend or not.
  Whoever has no party gets one. The other side sees `PartyInviteReceived` and answers with
  `RespondPartyInvite`; accepting is the same as `PartyJoin` with the code, and refusing sends the
  leader `PartyInviteDeclined`. Party codes work as before.
* **Player cards** (`GetPlayerCard`, `SessionSeat::card`): rank, record, global Elo, best
  premade team, CoH2 rank and country. The country is that of the linked Steam
  account, else that of the address, which needs `--geoip-csv <file>`: `first,last,CC` rows
  for IPv4 and IPv6, such as DB-IP's free "IP to Country Lite" CSV, or `network/bits,CC`.
  Addresses are never stored or sent.
* **Ladder.** A finished automatch updates each player's Elo for that army and queue (team
  Elo, K = 24) and their wins, losses and streak in `<data-dir>/ladder.json` (written
  atomically). `rank_from_elo` maps Elo to Rank 1 (760 or less) to Rank 20 (1900 or more),
  60 Elo a rank; 1000 Elo is Rank 5. `Leaderboard` and `Standings` read it back.
  A player's global Elo is the average of their rows by games; until ten games it leans on
  their CoH2 standing, or 1000. A new army, queue or premade team starts from it, between 700
  and 1850. Premade teams have records of their own (`teams` in the file).
* **Metrics** (`src/metrics.rs`): how many play, never who. `<data-dir>/server_metrics.json`
  (`poz2.server-metrics.v1`, readable by the server's user only) has for each of the last 90 days
  (UTC) the number of different players, the players of each client version, the most online at once
  and the matches played to the end, by kind (`automatch`, `automatch_vs_ai`, `custom`) and mode; also
  who is online now by version, players of the last 1, 7 and 30 days, and totals. It is written at
  most every 15 seconds, and every minute while nothing happens; a restart can lose the last seconds.
  To count nobody twice, `server_metrics_seen.json` keeps for 30 days a SHA-256 of each day's players
  with that day's own random salt. It has no keys, names or addresses, but whoever holds the file and
  a player's public key could check whether that player was there. Players without a key count
  once per connection. At most 20,000 players a day and 64 versions are told apart. A client
  names its version in the session `Hello` and, optionally, in `AuthProof` (`client_version`); older
  clients in the menu are `unknown`. `poz2-web` shows these numbers to the maintainers.

### Default server

`default_server_addr()` is the server a game offers when the player set none:
`play.poz2.org:7477`, or what `POZ2_DEFAULT_SERVER` said when the game was built (it is not read
at run time); `none` turns it off. This is the session address: the matchmaker is expected one
port higher, on 7478.

### Community directory

Players can point *Browse Matches* at a list of servers: set `POZ2_SERVER_DIRECTORY`, or
`"directory"` in `server.json`, to an `https://` URL or a local file. Nothing is set by
default.

```json
{
  "schema": "poz2.directory.v1",
  "servers": [
    { "name": "Community EU", "address": "eu.poz2.example:7778", "region": "EU" }
  ]
}
```

`address` is the matchmaker (`host` alone means port 7778).

## P2P room codes (Milestone 78)

With the `p2p` feature (on in `poz2-client`), *Host Online (P2P)* opens an
[iroh](https://iroh.computer) endpoint in front of the ordinary LAN lobby and shows a room
code (`POZ2-...`, base32 of the endpoint id, relay URL and direct addresses). *Join Room
Code* dials it: iroh punches through NAT where it can and falls back to a public relay, so
nobody forwards a port. The tunnel carries the unchanged lobby and lockstep frames
(`P2pTunnelHost` splices each stream into the host's TCP lobby; `P2pTunnelGuest` exposes a
loopback port the guest's `NetClient` dials).

iroh's crypto (`ring`) needs a C compiler for the target, so the feature is off by default
and the dedicated server builds without it: `cargo build --release -p poz2-net --bin
poz2-server` (also for `x86_64-unknown-linux-musl`).

### Short room codes

The matchmaker also swaps a ticket, or a `ServerRoomCode`, for a code of six characters that can
be read out (`RegisterRoomCode`, `ResolveRoomCode`). It carries none of the game. The host keeps a
`RoomCodeLease` open while the room is; the code dies with that connection, and after two hours
if nobody renews it. A guest hands whatever was typed to `resolve_room_code(matchmaker, text,
timeout)`, which returns a pasted `POZ2-...` ticket as it is and looks a short code up. Codes
use no `0`, `O`, `1`, `I` or `L`. One connection has one code and may ask 30 times a minute.

## Client-host fallback

When no dedicated server is available, any client can host the same session logic in-process:

```rust
let peer = GamePeer::host("0.0.0.0:7777", SessionConfig::default(),
                          PrivateEloStore::in_memory(), PeerConfig::default())?;
```

The hosting player takes seat 1 and is lobby host. Other players join with
`GamePeer::connect(addr, PeerConfig { failover_listen: Some("0.0.0.0:0".into()), .. })`,
so the match survives the host quitting.

## Game-loop contract for `GamePeer`

Call `poll()` every frame and act on what it returns:

| Event | The game does |
| --- | --- |
| `Net(MatchStart { lobby })` | build `SimWorld` from `lobby.seed`, `lobby.map`, `lobby.seats` |
| first world of a match launched (`SessionLobby::same_build` only) | send `WorldReady { match_id }`, show the `OpeningCount` that follows |
| `Net(Tick(bundle))` | apply each `(player_id, commands)`, step once, then `report_hash(tick, hash)` |
| `Net(SnapshotRequest { .. })` | `provide_snapshot(tick, hash, bytes)` of the current world |
| `Net(ResyncSnapshot { .. })` | load per `base` (`Snapshot`, `KeepWorld`, `FromStart`), apply `catch_up`, then `ack_resync(tick, hash, ok)` |
| `PromoteRequired { tick }` | `promote_to_host(tick, hash, bytes)` with the current world |
| `HostLost`, `Reconnected`, `Promoted` | show status; the peer reconnects by itself |

## Tests

`cargo test -p poz2-net --features p2p` runs the unit tests (the `m78_p2p_*` tunnel tests
need the feature), `tests/matchmaker.rs` (automatch pairing on an unvetoed map, the
ladder surviving a restart, the browser list), `tests/automatch_room.rs` and
`tests/matched_players.rs` (countdown, dodges, names, cards, the AI), `tests/team_chat.rs`,
`tests/rejoin_loops.rs` and `tests/refusals.rs` (coming back, and being told why not),
`tests/lobby_seats.rs` (armies, teams, starts, loadouts, map sides), `tests/friends.rs` (friends,
presence, party invitations), `tests/direct_messages.rs`, `tests/spectator_policy.rs` (who may watch), `tests/room_codes.rs`,
and `tests/loopback.rs`, which drives real TCP peers on 127.0.0.1 through 2v2 and 4v4 relay, spectator catch-up, disconnect / AI
takeover / handback, desync recovery, dedicated and client-host failover, both draft modes,
Elo, pause and rematch.
