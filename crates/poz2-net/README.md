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
  `ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up }`. The match never stops.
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
* Spectators (`Hello { spectator: true }`) get a snapshot, then live ticks.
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
to be reachable on TCP 7777: on a shared VPN such as Tailscale or WireGuard that is
automatic; otherwise forward that one port to the container. Host failover dials peers
directly, so it works where peers can reach each other (same LAN or the same VPN).

When every player has left a running or finished match, the server waits for the grace
window, archives the replay (with `--save-replays`) and opens a fresh lobby.

## Matchmaker, match browser and automatch (Milestone 78)

`poz2-server` also runs a matchmaker, on the session port plus one by default (TCP 7778
beside 7777; `--matchmaker-bind <addr>` moves it, `--matchmaker-bind off` turns it off).
Forward or expose that port too. It speaks the same length-prefixed JSON frames
(`NetMessage::Directory`):

* **Match list** (`ListMatches`): room id, title (`--title`), host, map, mode, seats
  filled/max, build version, and Open / Full / In-Game status for the server's custom
  lobby and every live automatch. The client's *Browse Matches* modal asks the server in its
  address box and every server of an optional community directory, measures ping, greys out
  other builds and joins with one click.
* **Automatch** (`QueueAutomatch { name, mode, faction, vetoes, client_version }`): 1v1 to
  4v4, one army (Soviet, Wehrmacht, USF, OKW, British) and up to three map vetoes. The queue
  pairs by Elo (a window of 150 that widens 10 a second up to 800), Allies against Axis,
  same build only, and picks a ranked map nobody vetoed. `--mirror-after-secs N` lets a
  player who waited N seconds face their own side. A match opens its own session (ports
  from `--session-ports LOW-HIGH`, any free port by default) with the seats reserved for the
  matched players.
* **The room.** Matched players first meet in their session's lobby
  (`SessionLobby::is_automatch`) for 30 seconds (`--automatch-countdown-secs N`; 0 starts as
  soon as all have joined). They talk, see each other's `PlayerCard` and pick starts
  (`ClaimStartSpot`). The match starts once everyone is there and either all are ready or
  `automatch_countdown_ms` has run out. Whoever leaves the room, or does not come within a
  minute, calls the match off and loses 15 Elo (never below 100). There is no other penalty
  and no waiting time for anybody. The others get `MatchAborted { priority_requeue: true }`
  and are back at the front of the queue, a party only as a whole; those who cannot be put
  back at once come first when they next search within ten minutes.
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
  Clients without a key still play, unverified, under any free name. A verified player sends
  the key in the session `Hello` too (`PeerConfig::pubkey_hex`); their seat is held for it.
  The book is `<data-dir>/identities.json` (`poz2.identities.v1`). `poz2-web` writes it as
  well, and the server takes changes in while it runs.
* **Player cards** (`GetPlayerCard`, `SessionSeat::card`): rank, record, global Elo, best
  premade team, CoH2 rank and country. Countries need `--geoip-csv <file>` with
  `network/bits,CC` or `first,last,CC` rows. Addresses are never stored or sent.
* **Ladder.** A finished automatch updates each player's Elo for that army and queue (team
  Elo, K = 24) and their wins, losses and streak in `<data-dir>/ladder.json` (written
  atomically). `rank_from_elo` maps Elo to Rank 1 (760 or less) to Rank 20 (1900 or more),
  60 Elo a rank; 1000 Elo is Rank 5. `Leaderboard` and `Standings` read it back.
  A player's global Elo is the average of their rows by games; until ten games it leans on
  their CoH2 standing, or 1000. A new army, queue or premade team starts from it, between 700
  and 1850. Premade teams have records of their own (`teams` in the file).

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
| `Net(Tick(bundle))` | apply each `(player_id, commands)`, step once, then `report_hash(tick, hash)` |
| `Net(SnapshotRequest { .. })` | `provide_snapshot(tick, hash, bytes)` of the current world |
| `Net(ResyncSnapshot { .. })` | load per `base` (`Snapshot`, `KeepWorld`, `FromStart`), apply `catch_up`, then `ack_resync(tick, hash, ok)` |
| `PromoteRequired { tick }` | `promote_to_host(tick, hash, bytes)` with the current world |
| `HostLost`, `Reconnected`, `Promoted` | show status; the peer reconnects by itself |

## Tests

`cargo test -p poz2-net --features p2p` runs the unit tests (the `m78_p2p_*` tunnel tests
need the feature), `tests/matchmaker.rs` (automatch pairing on an unvetoed map, the
ladder surviving a restart, the browser list), `tests/automatch_room.rs` and
`tests/matched_players.rs` (countdown, dodges, names, cards, the AI), `tests/team_chat.rs`, and `tests/loopback.rs`, which drives real
TCP peers on 127.0.0.1 through 2v2 and 4v4 relay, spectator catch-up, disconnect / AI
takeover / handback, desync recovery, dedicated and client-host failover, both draft modes,
Elo, pause and rematch.
