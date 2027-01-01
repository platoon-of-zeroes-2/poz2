# Hosting a POZ2 Dedicated Server (`poz2-server`)

`poz2-server` is a lightweight, headless dedicated multiplayer server and matchmaker for **Platoon of Zeroes 2**.
It requires **no GPU**, **no Steam account**, and **no Company of Heroes 2 game files** — it relays lockstep match orders, checks tick hashes, hosts the room browser, Automatch queues, Friends/Party invites, and optional replay archives.

Because lockstep RTS traffic consists only of tiny order packets (a few KB/s per player), a single **1 vCPU / 512 MB RAM** Linux VM or container comfortably handles dozens of simultaneous matches.

---

## Community Regional Servers Wanted

The default public server (`play.poz2.org`) runs in North America. We would love community-hosted regional and backup servers in:

- **Europe (EU)**
- **East Asia / Oceania (APAC)**
- **Redundant North America (NA)**

**Interested in hosting a regional or backup community server?** Reach out on [GitHub Discussions](https://github.com/platoon-of-zeroes/poz2/discussions) or [Discord](https://discord.gg/UrXw6WAsKr) — we are planning region-aware Automatch (preferring your selected/lowest-ping region, widening across regions based on queue size and wait time, and failing over cleanly across redundant nodes) and would love to coordinate community relay hosts!

*(For private groups, clans, or LAN parties, you never need permission or central DNS: players can enter your server's `host:7477` directly in the lobby.)*

---

## Quick Start with Docker (`ghcr.io`)

Official pre-built Linux images are published to GitHub Packages on every release:

```bash
docker run -d \
  --name poz2-server \
  --restart unless-stopped \
  -p 7477:7477/tcp \
  -p 7478:7478/tcp \
  -v poz2-data:/var/lib/poz2 \
  ghcr.io/platoon-of-zeroes/poz2-server:latest \
  --bind 0.0.0.0:7477 \
  --data-dir /var/lib/poz2 \
  --mode 4v4 \
  --name "My POZ2 Community Server" \
  --save-replays
```

### Docker Compose Example

```yaml
services:
  poz2-server:
    image: ghcr.io/platoon-of-zeroes/poz2-server:latest
    container_name: poz2-server
    restart: unless-stopped
    ports:
      - "7477:7477/tcp"
      - "7478:7478/tcp"
    volumes:
      - poz2_data:/var/lib/poz2
    command:
      - --bind=0.0.0.0:7477
      - --data-dir=/var/lib/poz2
      - --mode=4v4
      - --name=POZ2 Community Server
      - --save-replays

volumes:
  poz2_data:
```

> **Tip:** Give the ports the same number inside and outside the container (`7477:7477`, not `9000:7477`). The matchmaker tells players which port to join, and it only knows the one inside. For other ports change `--bind`: the matchmaker follows on the port after it.

---

## Required Ports

| Port (TCP) | Purpose |
| --- | --- |
| **`7477`** | Session port: every custom lobby and every Automatch (the address players enter in the client) |
| **`7478`** | Matchmaker, room browser, Automatch queues, Friends & Ladder (`bind + 1` by default) |

These two are all there is, however many matches are running. Only the server host needs inbound ports open — players dial out to it with zero port forwarding on their end.

If players are matched and the match is then called off with "Nobody reached the match's room", port `7477` is not open to them. The server's log says so as well (`nobody reached the room on port 7477`). Nobody loses Elo over it.

**Updating from before v0.96.2:** a server that still runs with `--session-ports 7800-7819` keeps giving each Automatch a port of its own, and needs that range open. Remove the option and the range to use the session port for everything.

---

## Useful CLI Flags

Run `docker run --rm ghcr.io/platoon-of-zeroes/poz2-server:latest --help` for the full list. Common options:

- `--name "EU Central POZ2"` — server name shown in the lobby browser.
- `--mode 4v4` — default custom lobby size (`1v1`, `2v2`, `3v3`, or `4v4`). The host of a lobby can change it there.
- `--custom-rooms 16` — most custom lobbies and matches at once. One lobby is always kept free for the next players until then.
- `--session-ports 7800-7819` — give each Automatch a port of its own from a range, which you then have to open too. Not needed otherwise.
- `--save-replays` — archive finished `.pz2rec` replays under `/var/lib/poz2/replays/`.
- `--spectator-delay-secs 120` — spectator delay in seconds (`0` for live).
- `--mirror-after-secs 180` — optionally allow Allies vs. Allies / Axis vs. Axis Automatch after N seconds in queue.
- `--allow-any-stats` — allow modded stats hashes in Automatch (only matching identical hashes together).

### Limits for One Address

So that one stranger cannot easily use up the whole server, one internet address (for IPv6, one `/64` network) gets no more than its share. The defaults leave room for a LAN party or a shared connection. `0` turns a limit off.

| Flag | Default | What it limits |
| --- | --- | --- |
| `--custom-rooms-per-address` | half of `--custom-rooms` | custom rooms in which everybody is from that address |
| `--matches-per-address` | `64` | unfinished Automatches in which every player is from that address, those against the AI included; matches against players from elsewhere never count |
| `--connections-per-address` | `256` | connections to the matchmaker (each client holds one or two) |
| `--new-players-per-address` | `200` | new players signing in within an hour |

Private and local addresses are never counted, so a LAN server or one behind a tunnel on the same host or network has no such limits.

> **Behind a relay or load balancer with a public address** (a VPS relay, a cloud TCP proxy), all players seem to come from one address. Set all four to `0` there and limit connections at the relay instead. When `--connections-per-address` turns people away, the server's log says so.

Whoever leaves without a word (power cut, sleep, lost network) is let go after two minutes in a lobby or on the result screen and after 20 seconds in a running match. An abandoned room then closes by itself.

### Persistent Data (`/var/lib/poz2`)

The `/var/lib/poz2` volume stores `elo.json`, `ladder.json`, `match_history.json`, `identities.json`, `friends.json`, `direct_messages.json`, and `replays/`. Updating the server is simply pulling the new image and restarting the container.

### One Player on Several Computers

- **With a Steam account.** A player who links the same Steam account on a second computer is one player on both: one name and tag, one rating, the same friends and messages. `identities.json` keeps the computers' public keys in the account's `linked_devices`. The player removes a lost computer on the `/link` page of the website (`poz2-web`), and the server lets go of it within a few seconds. Update `poz2-server` before or together with `poz2-web`: an older server turns an added computer away until it is updated.
- **With a device code.** A player without Steam makes a code in **Options → Profile** and enters it on the other computer. Both must use the same server. It keeps the player's key for at most five minutes, encrypted, in memory only, and hands it out once. The code itself never reaches the server, so neither its operator nor its log can tell what it passed on. Wrong codes are limited per connection and per address.

Files of earlier versions are read as they are, and nobody has to link again.

---

## Connecting Players to Your Server

1. Open **POZ2** → **Custom Match** or **Automatch**.
2. Enter your server address (`your-domain-or-ip:7477`) in the server field.
3. Match the server image tag to the client release version (e.g. `:v0.96.0` for `v0.96.0` clients) so lockstep version checks pass.

---

## Building From Source (Without Docker)

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --release --locked --target x86_64-unknown-linux-musl -p poz2-net --bin poz2-server
./target/x86_64-unknown-linux-musl/release/poz2-server --bind 0.0.0.0:7477 --data-dir /var/lib/poz2 --mode 4v4 --save-replays
```
