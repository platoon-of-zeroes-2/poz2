# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is live now, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Use the [Bug Report Form](https://poz2.org/bugs), open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby), or drop by [Fluxer](https://fluxer.gg/FIZtK81A) / [Discord](https://discord.gg/UrXw6WAsKr).

---

## Live Now — `v0.94.0` (Multiplayer Playtest Blitz, Lighting & SSAO, 6-Char Room Codes & CoH2 History Import)

- **Lighting & Visual Parity ("Un-bleaching" + SSAO):** Balanced ACES filmic tonemapping, reduced stacked flat ambient & fill lights, deepened armor steel shading & cavities, and added optional **Ambient Occlusion (SSAO)** on the High preset (including a startup fix for two Bevy 0.15.3 SSAO shader bugs) for crisp contact shadows under tracks, sandbags, and buildings
- **Custom Lobby & P2P Multiplayer Overhaul:** Short **6-character room codes** (with automatic fallback to wrapped full tickets), native cross-platform **`arboard`** clipboard, **5-second start countdown** with any-player **Cancel**, guest self-faction picking & human **Switch Team**, randomized Allies/Axis map sides, exclusive synced green/red/yellow start pins with self-unclaim, teammate Commanders & Bulletins shown in lobby, and P2P/session rejoin disconnect-loop fixes
- **First-Launch Onboarding, Steam Link & Auto-Update:** First-launch **Profile Setup** popup (Display Name + 1-click **Link Steam Account**), Display Name + Steam Link right inside **Options**, full **CoH2 per-board standings & recent CoH2 match history** imported onto `poz2.org/ladder`, public Ed25519-signed `poz2.org` auto-updates without `update.json`, canonical source tree-stamp matching across `poz2.org` & GitHub Releases, and a high-res **Main Menu** with center What's New highlights & community links
- **Combat, Unit, Audio & VFX Playtest Fixes (40+ Tickets):** Pathfinder 40%-HP execution rule (fixing rapid-fire full-HP sniper wipes), OKW sWS truck HQ flow + Flak Emplacement model + MG34 truck-HQ gate + reversible Forward Retreat, Panzer IV/armor targeting & squad target stickiness, real grenade throw wind-up, non-instant MG pack-up, per-squad FIFO upgrade queue (up to 5 queued), real building footprints + Exit Building button, comfortable `0.38` default volume, full parabolic mortar shell arcs & fixed incoming whistle audio, silenced `"It's an HMG!"` spam, S-Minefield 16-mine grid + signs + allied ghosts, CP-sorted doctrine abilities, and instant Quit Match for custom/AI games
- **Previous Highlights (`v0.85`–`v0.93.1`):** 30s Automatch staging room, Steam OpenID identity & Global ELO, clickable `coh2stats`-style Player Cards, Automatch vs. AI, scoped Team/All chat, anti-tamper stats hashing, garrison window firing cap, sniper 1-shot kills, M5 Quad .50 & Schwerer Panzer HQ AA flak, moving recon/smoke flights, Native Sandbox & DPS Inspector, Co-op Wave Defense, Replay Studio, Live Encyclopedia, Colorblind Palettes, 25 WWII General AI Personas, and Built-In Asset Packer

---

## Next Up — `v0.95.0` (Windows Code Signing, Craters as Cover & Fair-Play Polish)

- **Windows Trust, Packaging & Free Open-Source Code Signing ([plan](docs/plans/windows-code-signing-plan.md)):**
  - Embed a real Windows `.ico` icon and `VERSIONINFO` metadata (`ProductName`, `FileDescription`, `Version`, `LegalCopyright`) in `poz2-client.exe`
  - Offer a clean `.zip` / Windows installer built natively on GitHub Actions (`windows-latest` MSVC) alongside the standalone `.exe`
  - Apply for **[SignPath Foundation](https://signpath.org/)** free open-source code signing (GPL-3.0) wired into GitHub Actions so Windows Defender and SmartScreen trust official builds with zero warnings
- **Craters as Real Cover:** Shell craters dynamically creating yellow light cover and heavy craters / aircraft wrecks creating green heavy cover
- **Competitive & Fair-Play Polish:** Replay Fair-Play Auditor (flags suspicious fog-of-war clicks/camera snaps), country GeoIP table (`--geoip-csv`) enabled on `play.poz2.org`, Ed25519 proof-of-key signature verification on `/link`, and reserving `"Commander"` against name-squatting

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
