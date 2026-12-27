# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is live now, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Use the [Bug Report Form](https://poz2.org/bugs), open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby), or drop by [Fluxer](https://fluxer.gg/FIZtK81A) / [Discord](https://discord.gg/UrXw6WAsKr).

---

## Live Now — `v0.93.0` (Competitive Automatch, Steam Identity, Player Cards & Scoped Chat)

- **30-Second Competitive Automatch Room & Dodge Protection:** Pre-match staging room with green/red/yellow spawn pin claiming, match-found audio chime + taskbar flash, ELO-only dodge penalty (`-15` ELO, zero queue cooldown), and automatic priority requeue for players who stayed
- **Ed25519 Identity, Steam OpenID Link & CoH2 Standings Import:** Local `identity.key` authentication, browser Steam OpenID 2.0 linking & lost-key recovery at `https://poz2.org/link`, automatic Relic CoH2 ladder rank import, anti-name-stealing, and composite Global Player ELO
- **Live `coh2stats`-Style Player Cards:** Click any player in Automatch, Session Rooms, Players tab (`L`), or Ladder for full stats, team averages, win odds, and optional OBS `current_match.json` export
- **Automatch vs. AI:** Solo or party queue against Standard/Hard/Expert AI with 20s AI auto-fill and **Launch Now**
- **Real Server-Enforced Team / All Chat Everywhere:** Scoped Team vs. All chat across Automatch rooms, Session Rooms, Loading Screens, and live matches, plus `/mute`, opt-in profanity filter, and LAN Host chat fix
- **Direct Website Downloads (`poz2.org`):** 1-click Windows `.exe` (`/download/windows`) and Linux (`/download/linux`) downloads with SHA-256 checksums, Windows SmartScreen guidance, and community links
- **Previous Highlights (`v0.85`–`v0.92.2`):** Anti-tamper vanilla stats SHA-256 verification, garrison window firing cap, sniper 1-shot kills, AT/field gun suppression immunity, M5 Quad .50 & Schwerer Panzer HQ AA flak, moving recon/smoke flights, Native Sandbox & DPS Inspector, Co-op Wave Defense, Replay Studio with Auto-Highlights & Free-Cam, Live Encyclopedia, Colorblind Palettes, Tactical Callout Log, `poz2 mod-check` & Hot-Reload, Arranged-Team Parties, Delayed Live Spectating (`-2m 00s`), 25 WWII General AI Personas, Post-Match AI Coach, Spatial Audio, and Built-In Asset Packer

---

## Next Up — `v0.94.0` (Playtest Fixes, Windows Trust & Lighting Parity)

- **Live Human Playtest Fixes (Top Priority):** Bugs, layout/HUD polish, balance, and multiplayer edge cases surfaced by real human 1v1–4v4 playtests
- **Windows Trust, Packaging & Free Open-Source Code Signing ([plan](docs/plans/windows-code-signing-plan.md)):**
  - Embed a real Windows `.ico` icon and `VERSIONINFO` metadata (`ProductName`, `FileDescription`, `Version`, `LegalCopyright`) in `poz2-client.exe`
  - Build official Windows releases natively on GitHub Actions (`windows-latest` MSVC) and offer a clean `.zip` / Windows installer alongside the standalone `.exe`
  - Apply for **[SignPath Foundation](https://signpath.org/)** free open-source code signing (GPL-3.0) wired into GitHub Actions so Windows Defender and SmartScreen trust official builds with zero warnings
- **Lighting & Visual Parity Pass ("Un-bleaching" Maps & Vehicles):** Dial back stacked flat ambient/fill light, add optional **SSAO** for dark contact shadows under tracks, buildings, and sandbags, tune tonemapping (`ACES`/`AgX`), and tighten legacy `_dif`/`_spc` vehicle roughness so armor looks gritty and heavy like Essence Engine
- **Craters as Real Cover:** Shell craters dynamically creating yellow light cover and heavy craters / aircraft wrecks creating green heavy cover
- **Competitive & Fair-Play Polish:** Replay Fair-Play Auditor (flags suspicious fog-of-war clicks/camera snaps), country GeoIP table (`--geoip-csv`) enabled on the public matchmaker, and Ed25519 proof-of-key signature verification on `/link`

---

## Toward `v1.0.0` & Beyond

- **Visual & Animation Parity:** Further ragdoll, destruction, snow/mud deformation, and crew animation polish
- **Modding & Optional Cosmetics:** Custom-faction lobby & build-menu wiring so modded factions/squads are playable end-to-end; optional client-side cosmetics (off by default)
- **Known Architecture Tradeoff (Pure Lockstep & Fog of War):** Like retail CoH2, StarCraft II, and AoE, POZ2 uses deterministic lockstep, which stops unit-stat tampering (via `state_hash` + `stats_hash`) but cannot cryptographically prevent client-side Fog-of-War maphacks because every peer simulates the full battlefield locally. Closing that would require a server-authoritative, fog-filtered simulation architecture — not currently committed to the roadmap, though replay-based fair-play auditing is planned.

---

## Want to Contribute?

Great starting areas for new contributors:
- **Playtesting & Bug Reports:** Test 1v1–4v4 skirmishes, Automatch, P2P room codes, and Windows↔Linux crossplay; attach `crash.log` / `poz2.log` to issues.
- **Render / Shaders (`crates/poz2-render`):** Bevy 0.15 / WGSL terrain, lighting, SSAO, VFX, and HUD polish.
- **Simulation & AI (`crates/poz2-sim`):** Pure Rust with zero Bevy dependency and fast unit tests + headless soak tests.
- **Networking & Replays (`crates/poz2-net`, `crates/poz2-replay`):** Lockstep protocol, matchmaker, and `.pz2rec` auditing/scrubbing.
