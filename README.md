# Platoon of Zeroes 2 (POZ2) — Open Beta

A from-scratch open-source engine reimplementation for *Company of Heroes 2*, like OpenMW,
OpenXcom or ScummVM are for their games. It contains zero Relic source code and zero Relic
assets, and it needs a copy of the game that you legally own. Not affiliated with or
endorsed by Relic Entertainment or SEGA.

Platoon of Zeroes 2 is a cross-platform (**Linux + Windows**) engine written in Rust. It
reads the game's data at runtime from your own installation of *Company of Heroes 2*;
nothing from the game is stored in this repository or in any release package.

> **Open Beta — Playtesters & Contributors Wanted!**
> Grab the latest single-file Windows (`.exe`) or Linux build directly from **[poz2.org](https://poz2.org)** (or [GitHub Releases](https://github.com/platoon-of-zeroes/poz2/releases/latest)) and play using your existing Steam copy of Company of Heroes 2. Join the community on **[Fluxer (Primary)](https://fluxer.gg/FIZtK81A)** or **[Discord (Bridged)](https://discord.gg/UrXw6WAsKr)**, and see **[ROADMAP.md](ROADMAP.md)** for what's in progress — bug reports and PRs are very welcome!
>
> **Dedicated Server (`poz2-server`):** Self-host with `docker pull ghcr.io/platoon-of-zeroes/poz2-server:latest` — see **[docs/hosting-a-server.md](docs/hosting-a-server.md)** for setup, ports, and regional/redundant community hosting (NA, EU, East Asia).

## What's Working vs. What's Missing

POZ2 plays full skirmish and multiplayer matches today. It is a beta, not a finished
replacement for the retail game.

| | What's working today |
| --- | --- |
| **Armies & maps** | All 5 multiplayer factions and the 44 maps of the retail ranked pool, plus community and Workshop `.sga` maps |
| **AI** | 20 difficulty levels without resource or vision cheats, and 25 WWII general personas |
| **Multiplayer** | 1v1 to 4v4 between Linux and Windows over LAN, room codes or a `poz2-server`: parties, Automatch and an ELO ladder, rejoin after a disconnect, delayed live spectating |
| **Replays** | Replay Studio: scrub both ways, automatic highlights, free camera, resume a match from any moment (POZ2's own `.pz2rec` format) |
| **More ways to play** | Offline Sandbox with a unit spawner and damage inspector; Co-op Wave Defense against the AI |
| **Modding** | Native TOML/JSON mod packs with an in-game manager, for skirmish and LAN; scenario scripts, offline only for now |
| **Tools** | Unit & commander encyclopedia read live from your install; in-game Asset Packer (about 34 GB down to 9.5 GB) |

| | What's missing |
| --- | --- |
| **Singleplayer** | No campaigns, no Theater of War, no Ardennes Assault |
| **Retail online play** | No crossplay with Relic's or Steam's servers: POZ2 players only meet POZ2 players |
| **Retail replays** | No playback of `.rec` files; the `poz2` command-line tool can only read what is in them |
| **Retail mods & scripts** | No SCAR scripting, so retail game modes and win-condition mods do not run |
| **Custom factions** | Mod packs can describe them, but no lobby entry or build menu lets you play them yet, and no building trains a mod's new squads |
| **Looks** | Visuals, animations and shaders are still behind the retail Essence Engine and being worked on |
| **Playtesting** | Testing by real players in 1v1 to 4v4 matches is still under way. Expect bugs and balance issues, and please [report them](https://github.com/platoon-of-zeroes/poz2/issues) |

## Quick Start

```bash
# Launch the 3D Bevy client on Langreskaya (or pass --map <name> for any of the 225 CoH2 maps)
cargo run --release -p poz2-render -- --map langres.sgb

# Auto-detect your local Steam CoH2 install (or pass --coh2-dir / set COH2_DIR)
cargo run -p poz2-cli -- info

# List files in the mounted VFS
cargo run -p poz2-cli -- ls "scenarios/mp/" --limit 25

# Decode a real RGD attribute file (abilities, units, weapons)
cargo run -p poz2-cli -- rgd "attrib/abilities/blank_ability_slot.rgd"

# Inspect a real multiplayer map's terrain, heightfield, impassability & capture points
cargo run -p poz2-cli -- map "2p_coh2_resistance"

# Run a deterministic headless skirmish benchmark with two no-cheat AI controllers
cargo run -p poz2-cli -- sim-bench "2p_coh2_resistance" --ticks 4800

# Print unit stats read live from your install (docs/unit-stats.md)
cargo run -p poz2-cli -- stats --unit grenadier
cargo run -p poz2-cli -- stats --markdown
```

## Screenshots (`v0.97.0`)

| Borderless Automatch War Room | Aerial Map Veto Modal |
| --- | --- |
| ![Borderless Automatch War Room](docs/screenshots/automatch-war-room.jpg) | ![Aerial Map Veto Modal](docs/screenshots/map-vetoes.jpg) |

| Interactive Encyclopedia (Field Manual Parchment) | Commander Loadouts & Ability Dossier |
| --- | --- |
| ![Interactive CoH2 Encyclopedia](docs/screenshots/encyclopedia.jpg) | ![Commander Loadouts & Ability Dossier](docs/screenshots/loadouts.jpg) |

| Custom Match Lobby & Match Rules | Fractured Winter Ice & Combat |
| --- | --- |
| ![Custom Match Lobby & Match Rules](docs/screenshots/match-rules-lobby.jpg) | ![Fractured Winter Ice & Combat](docs/screenshots/winter-frozen-ice.jpg) |

| Battlefield, Lighting & SSAO (Langres) | Katyusha Rocket Salvo & HUD |
| --- | --- |
| ![Battlefield, Lighting & SSAO](docs/screenshots/battlefield-houses.jpg) | ![Katyusha Rocket Salvo & HUD](docs/screenshots/katyusha-salvo.jpg) |

*(Captured live in `poz2-client` on Linux with High preset + SSAO using assets loaded from a local Steam copy of Company of Heroes 2.)*

## What's New & Standout Features

- **Native Linux ↔ Windows Crossplay** — True 64-bit native Linux and Windows builds using Bevy / wgpu (Vulkan & DX12) with bit-identical deterministic 8 Hz lockstep multiplayer.
- **Disconnect & Rejoin Live Matches** — Drop out or crash mid-game and seamlessly catch back up into the live match without breaking the lobby.
- **AI Copilot (`F11`)** — Hand off or take back control of your army at any moment mid-match, or let the AI take over for a disconnected teammate.
- **YouTube-Style Scrubbable Replays + Resume From Replay** — Jump forward and backward freely through `.pz2rec` replays, or pause at any moment and **Resume Playing** from that exact tick against AI or friends.
- **Confidential Team Pick & Optional Co-op Rules** — Pick start positions privately with your teammates, optionally enable taxed Resource Transfers, Unit Transfers, Orders-While-Paused, or Walk-in Trenches.
- **No-Cheat 20-Level Tactical AI** — Zero resource hacks or maphacks; observes strictly through Fog of War and issues the same orders as a human player across 1v1–4v4.
- **Zero-Port-Forward P2P & Lightweight Dedicated Server** — Host directly or run `poz2-server` anywhere, with Ed25519-signed auto-updates and full remappable hotkeys.

## Goals

1. **Use your own Steam installation** — POZ2 reads game data (`RelicCoH2.module`, SGA v7 archives, RGD attributes, SGB maps, textures, audio) directly from a legitimate local copy of *Company of Heroes 2*. **No copyrighted Relic assets, binaries, or code are included in this repository.**
2. **Native Linux & Windows** — First-class cross-platform Rust architecture (`wgpu` / Vulkan / DX12 planned for the 3D client, cross-platform Steam library discovery, normalized VFS).
3. **Deterministic 8 Hz Headless Simulation** — Clean separation between the tactical RTS simulation (`poz2-sim`) and the renderer so matches can run lockstep in multiplayer, replay deterministically, and execute at 1000x+ speed headless for AI evaluation and training.
4. **No-Cheat Challenging AI (+ AI Model Commander)** — Zero hidden resource multipliers or maphacks. Every AI controller observes the battlefield strictly through fog-of-war snapshots and issues the exact same commands as a human player, supporting both a fast tactical micro engine and pluggable external AI models (local LLMs or trained neural/RL policies).

## Workspace Layout

| Crate | Purpose |
| --- | --- |
| `crates/poz2-vfs` | Cross-platform Steam discovery, `RelicCoH2.module` parser, SGA v7 archive reader (zlib + CRC32), Virtual File System |
| `crates/poz2-chunky` | Relic Chunky v3 (`FOLD` / `DATA`) binary container parser |
| `crates/poz2-rgd` | Relic Game Data (`AEGD`) attribute tree decoder with Bob Jenkins `lookup2` key hashing & dictionary |
| `crates/poz2-map` | Scenario `.info` + `.sgb` terrain heightfield, impassability grid, and capture-point loader |
| `crates/poz2-sim` | Deterministic 8 Hz headless RTS simulation, fog-of-war observation API, and pluggable no-cheat AI controller trait |
| `crates/poz2-cli` | `poz2` CLI for inspecting installs, VFS, SGA archives, RGD stats, maps, and headless sim benchmarks |
| `crates/poz2-render` | Native Linux + Windows **Bevy 3D** client rendering real `.sgb` heightfields, map textures, capture points, RTS camera, and live no-cheat AI skirmishes |
| `crates/poz2-version` | Build stamp (`v0.65.0 (abc1234)`: workspace version + git commit), the lobby's same-build check, and Ed25519 release signing |
| `crates/poz2-net` | Lockstep session server (`poz2-server`), lobby protocol and the signed host-release offer |
| `crates/poz2-web` | `poz2-web`: optional self-hosted bug-report site and update host |
| `crates/poz2-replay`, `crates/poz2-art` | Retail `.rec` replay parser; texture and model decoding |

## Friend Bundles (Windows & Linux, Milestone 54)

`scripts/package-friends.sh` builds unzip-and-double-click packages under `dist/`
(ignored by git):

- `dist/PlatoonOfZeroes2-Linux-x64-v<version>.tar.gz`: `poz2-client`, `poz2-server`,
  `Play-PlatoonOfZeroes2.sh` (opens the main menu), `PlatoonOfZeroes2.desktop`,
  `Install-Menu-Shortcut.sh`, `server.example.json`, `README-FIRST.txt`.
- `dist/PlatoonOfZeroes2-Windows-x64-v<version>.zip`: `poz2-client.exe` (no console window in release
  builds), `poz2-server.exe`, `Play-PlatoonOfZeroes2.bat`, `server.example.json`,
  `README-FIRST.txt`. Built when a Windows binary exists or a Windows linker
  (MinGW-w64 or `cargo-xwin`) is installed; otherwise run the **Release**
  workflow (`.github/workflows/release.yml`), which builds both bundles on GitHub's
  Windows and Linux runners.

`--server host:port` (or `FRIEND_SERVER=host:port`) bakes a `server.json` into the
bundles so the main menu's **Connect to Server** button joins that server in one
click. The script refuses to package anything but POZ2's own files: no Company of
Heroes 2 data ever ships.

**Auto-update.** The game looks for a newer build at launch (4 s budget, silent when
offline) and downloads it in the background while you use the menus. A banner in the corner
shows the version, the progress and the speed, with **SKIP** to leave it for now. The
download is refused unless its size and SHA-256 match the manifest. Nothing restarts by
itself: once the new build is in place the banner offers **RESTART TO APPLY**, which starts
the game again with the same arguments, and **LATER**, which keeps it for the next start.
`--no-update` turns the check off. It asks, in order:

1. a self-hosted update server, when `update.json` names one (`url` and `token`; the
   bundle script writes it from `~/.config/poz2/update-token` and `--update-url`);
2. the project's GitHub Releases (`github_repo`, default `platoon-of-zeroes/poz2`),
   only when the build carries a release public key or `allow_unsigned` is set.

`update.json` keys, all optional: `url`, `token`, `github_repo`, `bug_report_url`,
`allow_unsigned` (accept unsigned or custom builds; off by default). A lobby
**VERSION MISMATCH** banner gets an **[Update & Restart]** button, and when the host runs
a newer signed release the lobby offers it as well. `scripts/publish-release.sh`
publishes to a self-hosted server; details in `crates/poz2-web/README.md`.

**Release signing (Milestone 76).** Official releases carry an Ed25519 signature
(`manifest.json.sig`, pure-Rust `ed25519-dalek`) over the release manifest, which lists
every binary's SHA-256. The client verifies the signature and then each file's SHA-256
before it swaps anything in; a tampered or unsigned release is refused unless the
player opted in with `allow_unsigned`.

```bash
poz2 keygen                         # ~/.config/poz2/release-keys/poz2-release.{key,pub}; refuses a git work tree
poz2 sign-release dist/manifest.json  # writes dist/manifest.json.sig
poz2 verify-release dist/manifest.json --pubkey <64 hex>
```

The public key is baked in at compile time from `POZ2_RELEASE_PUBKEY` (64 hex). A build
without it is a **dev build**: it never takes a GitHub release unless `allow_unsigned`
is set, and `poz2 verify-release` needs `--pubkey`. The release workflow signs with the
`POZ2_RELEASE_SIGNING_KEY` secret when it is set; the secret key never enters the
repository.

**Finding the game.** `--coh2-dir`, then `COH2_DIR`, then the folder saved in
`profiles.json`, then `coh2_path.txt` beside the executable, then Steam: the registry
and every drive letter on Windows; native, Flatpak and Snap Steam plus `/mnt/*`
libraries on Linux; every `libraryfolders.vdf` (old and new format). If all of that
fails, a **Locate Company of Heroes 2** window lets the player paste, browse to or
click the folder, and remembers it.

**Compact Local Asset Folder.** `poz2 pack-assets <out-dir>` copies only the files POZ2
reads out of your install into a folder a third of its size (34.3 GB to 9.5 GB; no
campaign movies, single-player missions, low-detail archives, other languages or numbered
vehicle skins), checks every file and writes a small `RelicCoH2.module` to mount them.
`--dry-run` shows the sizes first. Point `--coh2-dir`, `COH2_DIR` or `coh2_path.txt` at
the folder, try it with `poz2 --coh2-dir <out-dir> info`, and Steam's copy can go.
Workshop maps are not copied; put their `.sga` files in the folder's `mods/`. *For
personal local use only, from a copy of the game you legally own: the packed files remain
their owners' property and must never be shared, uploaded or committed. POZ2 ships none of
them.*

**Data folder.** `profiles.json`, `options.json`, `keybinds.json`, `replays/`,
`elo.json`, `last_rejoin.json`, `mods/`, `poz2.log` and `crash.log` live in
`%APPDATA%\poz2` on Windows and `$XDG_DATA_HOME/poz2` (default
`~/.local/share/poz2`) on Linux; `POZ2_DATA_DIR` overrides it.

**Encyclopedia alone.** `poz2-client --encyclopedia` opens the unit and commander encyclopedia in
about two seconds, without a map or a match. **MODS** in its header switches mods on and shows what
they change.

**Menu or quick match.** `--menu`, `"open_menu": true` in `server.json`, or a
double-click (no arguments, no terminal) opens the main menu; `poz2-client` run
from a terminal without flags still starts the quick skirmish.

**Mods.** Native mod packs are folders of TOML or JSON: balance changes, new squads and
custom factions, without touching the engine or the game's files. Turn them on under
**Mods** in the lobby, for skirmish and LAN matches. New squads and custom factions load but
cannot be picked in a match yet. Guide: [docs/modding.md](docs/modding.md),
example: [mods/examples/sample-balance-mod](mods/examples/sample-balance-mod).

## Dedicated Server & Community Hosting

Want to run a private clan/LAN server — or help host a **Europe**, **East Asia**, or **redundant North America** community server? Official lightweight Docker images (`ghcr.io/platoon-of-zeroes/poz2-server`) require no GPU and no game files. See **[docs/hosting-a-server.md](docs/hosting-a-server.md)** for one-command Docker setup and how to reach out about regional community hosting.

## Versions (Milestone 65)

The workspace version in `Cargo.toml` follows `0.<milestone>.<patch>`: Milestone 65 is
`0.65.0`, a fix on top of it `0.65.1`. `crates/poz2-version` adds the short git commit at
compile time (or `POZ2_GIT_SHA` from the environment), so every binary knows exactly
which build it is:

- `--version` on `poz2-client`, `poz2-server`, `poz2` and `poz2-web`
  prints `0.65.0 (abc1234)`; the window title, the first line of `poz2.log` and the
  bottom-right corner of the Main Menu & Lobby show `v0.65.0 (abc1234)`.
- Lockstep multiplayer needs every player on the same build. Each client announces its
  build when it joins (LAN host or dedicated server); the lobby shows a red
  **VERSION MISMATCH** banner naming whoever differs, Start and Ready refuse, and a
  Milestone 65 `poz2-server` also refuses to start a draft or match until the builds
  match. A server from before Milestone 65 cannot pass builds on, so its lobbies show no
  warning.
- Friend bundles carry the version in their names (`PlatoonOfZeroes2-Windows-x64-v0.65.0.zip`)
  and in `README-FIRST.txt`.
- Official tagged builds also embed a 12-hex canonical source **tree stamp** (`Cargo.toml` + `crates/`) so identical builds published on `poz2.org` and GitHub Releases match seamlessly in multiplayer lobbies.
- **Report Bug** (pause menu, and the lobby's bottom-right corner) opens `https://poz2.org/bugs` (or the site named by `bug_report_url` in `update.json`), with build, map and army filled in. Without one it opens a pre-filled GitHub issue (version, commit, OS, map, faction and a short template). No player names, addresses, tokens or file paths go into the link.

## Code Signing Policy & Privacy

- **Code Signing Policy:** Free Windows code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/) (application pending/active for official `platoon-of-zeroes/poz2` releases). Official signed Windows binaries are built exclusively from tagged commits on GitHub-hosted runners via [`.github/workflows/release.yml`](.github/workflows/release.yml) and approved by the project maintainers (`platoon-of-zeroes-2`). Release manifests are additionally verified client-side with an Ed25519 signature (`manifest.json.sig`).
- **Privacy:** POZ2 collects zero telemetry, analytics, or advertising data. Multiplayer connections send only match/lobby state to the server or P2P host you join. Optional Steam account linking at `https://poz2.org/link` uses Steam OpenID 2.0 (POZ2 never sees your Steam password or private account details) and stores only your public Steam ID, Steam display name, country, and public CoH2 ladder standings/recent match history; the public ladder displays your display name, country, and standings, never your Steam ID.

## Legal

Platoon of Zeroes 2 is a from-scratch open-source engine reimplementation, like OpenMW,
OpenXcom or ScummVM. It contains zero Relic source code and zero Relic assets, reads the
copy of *Company of Heroes 2* that you legally own at runtime, and is not affiliated with or
endorsed by Relic Entertainment or SEGA. *Company of Heroes* is a trademark of its owners,
used here only to say what the engine is compatible with.

- `scripts/public-hygiene-check.sh` fails if any tracked file is a Relic game file
  (`.sga`, `.rgd`, `.sgb`, `.ucs`, ...) or names a private host, user or home folder; the
  release workflow runs it first.
- POZ2 does **not** ship any copyrighted assets, shaders, audio, scripts, or executables from *Company of Heroes 2*.
- POZ2 does **not** bypass Steam DRM or crack the original game; you must own a legitimate installation of *Company of Heroes 2* to provide game data.
- All engine code is original Rust, written from documented data format layouts and observable gameplay mechanics.

## License

Platoon of Zeroes 2 is free software licensed under the **GNU General Public License v3.0 or later (GPL-3.0-or-later)**. See [LICENSE](LICENSE) for the full text.

Contributions are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md), [docs/unit-stats.md](docs/unit-stats.md), [docs/modding.md](docs/modding.md), and [ROADMAP.md](ROADMAP.md) to get started.
