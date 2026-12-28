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
  -p 7800-7819:7800-7819/tcp \
  -v poz2-data:/var/lib/poz2 \
  ghcr.io/platoon-of-zeroes/poz2-server:latest \
  --bind 0.0.0.0:7477 \
  --data-dir /var/lib/poz2 \
  --mode 4v4 \
  --session-ports 7800-7819 \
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
      - "7800-7819:7800-7819/tcp"
    volumes:
      - poz2_data:/var/lib/poz2
    command:
      - --bind=0.0.0.0:7477
      - --data-dir=/var/lib/poz2
      - --mode=4v4
      - --session-ports=7800-7819
      - --name=POZ2 Community Server
      - --save-replays

volumes:
  poz2_data:
```

> **Tip:** On Linux hosts without port conflicts, you can also use `network_mode: host` instead of mapping a port range if you want unlimited ephemeral automatch session ports.

---

## Required Ports

| Port (TCP) | Purpose |
| --- | --- |
| **`7477`** | Main custom lobby / session port (the address players enter in the client) |
| **`7478`** | Matchmaker, room browser, Automatch queues, Friends & Ladder (`bind + 1` by default) |
| **`7800–7819`** | Dedicated Automatch match ports (matches `--session-ports 7800-7819`; widen if hosting >20 concurrent Automatch games) |

Only the server host needs inbound ports open — players dial out to it with zero port forwarding on their end.

---

## Useful CLI Flags

Run `docker run --rm ghcr.io/platoon-of-zeroes/poz2-server:latest --help` for the full list. Common options:

- `--name "EU Central POZ2"` — server name shown in the lobby browser.
- `--mode 4v4` — default custom lobby size (`1v1`, `2v2`, `3v3`, or `4v4`).
- `--save-replays` — archive finished `.pz2rec` replays under `/var/lib/poz2/replays/`.
- `--spectator-delay-secs 120` — spectator delay in seconds (`0` for live).
- `--mirror-after-secs 180` — optionally allow Allies vs. Allies / Axis vs. Axis Automatch after N seconds in queue.
- `--allow-any-stats` — allow modded stats hashes in Automatch (only matching identical hashes together).

### Persistent Data (`/var/lib/poz2`)

The `/var/lib/poz2` volume stores `elo.json`, `ladder.json`, `match_history.json`, `identities.json`, `friends.json`, and `replays/`. Updating the server is simply pulling the new image and restarting the container.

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
