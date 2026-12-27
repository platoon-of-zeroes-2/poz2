# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is live now, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Use the [Bug Report Form](https://poz2.org/bugs), open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby), or drop by [Fluxer](https://fluxer.gg/FIZtK81A) / [Discord](https://discord.gg/UrXw6WAsKr).

---

## Live Now — `v0.94.1` (3× FPS Boost, Building FOW Memory, Realistic Ice & Tank Wrecks, USF Racks & Crew Vet, Windows `.ico` / `VERSIONINFO`)

- **3× Performance & Display Polish (`v0.94.1`):** Fixed Bevy compute-worker thrashing (~55–64 FPS → ~160 FPS at 4K High, 1% lows ~27 → ~110 FPS), added safe Fullscreen/Borderless switching & same-frame `UiScale`, restored war-like beveled Main Menu buttons alongside the center What's New panel, fixed Automatch contrast, fixed between-match audio loss (`Ctrl+M` mute + badge), and embedded Windows `.ico` + `VERSIONINFO` into `poz2-client.exe` (SignPath Foundation application submitted)
- **Fog of War, Visuals & USF Polish (`v0.94.1`):** Hidden unexplored enemy bases + frozen last-seen FOW building ghosts, hidden enemy upgrade `%` & active commander selection, dark translucent river ice + ice-sinking fix, richer damaged tank wrecks & ammo cook-off VFX, organic Bazooka smoke & handheld AT aim/reload cadence fixes, physical USF Weapon Racks, USF Vehicle Crew XP transfer & AI self-repair, abandoned-vehicle vet reset, Major rally beacon ghost, retreating `!` glow, clickable allied squads, 6.0 m Soviet sandbags, and live Steam Verified ★ / CoH2 ladder sync
- **Multiplayer Playtest Overhaul & Lighting (`v0.94.0`):** Balanced ACES lighting & SSAO contact shadows, 6-char P2P room codes + `arboard` clipboard, 5s start countdown with any-player cancel, guest self-faction + Switch Team + randomized map sides + exclusive synced start pins, first-launch Profile Setup + full CoH2 standings/recent matches import on `poz2.org`, public Ed25519-signed `poz2.org` auto-updates + canonical tree stamps, and 40+ combat/audio/VFX playtest fixes
- **Previous Highlights (`v0.85`–`v0.93.1`):** 30s Automatch staging room, Steam OpenID identity & Global ELO, clickable `coh2stats`-style Player Cards, Automatch vs. AI, scoped Team/All chat, anti-tamper stats hashing, garrison window firing cap, sniper 1-shot kills, M5 Quad .50 & Schwerer Panzer HQ AA flak, moving recon/smoke flights, Native Sandbox & DPS Inspector, Co-op Wave Defense, Replay Studio, Live Encyclopedia, Colorblind Palettes, 25 WWII General AI Personas, and Built-In Asset Packer

---

## Next Up — `v0.95.0` (Craters as Cover, Replay Fair-Play, Windows Packaging & SignPath CI)

- **Craters as Real Cover:** Shell craters dynamically creating yellow light cover and heavy craters / aircraft wrecks creating green heavy cover
- **Competitive & Fair-Play Polish:** Replay Fair-Play Auditor (flags suspicious fog-of-war clicks/camera snaps), country GeoIP table (`--geoip-csv`) enabled on `play.poz2.org`, Ed25519 proof-of-key signature verification on `/link`, and reserving `"Commander"` against name-squatting
- **Windows Packaging & SignPath CI ([plan](docs/plans/windows-code-signing-plan.md)):** Native GitHub Actions `.zip` packaging alongside `.exe` and SignPath GitHub Actions signing job ready for approval
- **Parity & AI Polish:** Barbed wire hard-blocking enemy infantry (`BUG-685`), high-res 4K minimap (`BUG-671`), and an AI honing pass (eliminating base infantry blobbing, preventing unprotected MG pushes, and actively using recon call-ins, flares, Pioneers, and cheap scout screens)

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
