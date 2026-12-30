# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is live now, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Use the [Bug Report Form](https://poz2.org/bugs), open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby), or drop by [Fluxer](https://fluxer.gg/FIZtK81A) / [Discord](https://discord.gg/UrXw6WAsKr).

---

## Live Now — `v0.96.0` (4K War Room UI, Friends & Parties, Cross-OS Determinism & 60+ Playtest Fixes)

- **4K UI, Social, Replays & Cross-OS Lockstep (`v0.96.0`):** Forged steel/brass 4K UI & WWII dossier cards, Full-Screen multi-mode/dual-side Automatch War Room with Live Queue Pulse & `#1` Ladder Position, Unified Match Lobby & Match Rules popout, In-Game Friends + Live Presence + 1-click Party Invites, per-size soft map vetoes, Watch Live opt-out, floating Encyclopedia, Resume from Replay faction takeover, bit-identical Linux↔Windows portable math + live Desync Modal & 1-click Resync/Rejoin, Under-Attack voice alerts, Fullscreen mouse/edge-pan fix, dynamic `1`–`9` roster sorting, 44-map minimap border audit, directional cover + 10 m negation, AT-gun reverse/cover/pack-up loop fix, KV-8 & infantry flamethrowers, OKW King Tiger call-in, Prioritize Vehicles, White Phosphorus, Salvage, CP XP pacing, partial building destruction, anti-tiling river ice, crimson blood, upright LMG bipods, and back-mounted flamethrower tanks
- **Tank Impact, Ricochet & Muzzle Blast VFX (`v0.95.2`):** Glowing flying deflected shell ricochets with smoke/ember tails & directional spark fans, explosive penetration bursts + blast soot + cooling molten armor glow anchored to exact loaded hull meshes, twin muzzle-brake side gas jets + ground dust/snow shockwaves, glowing tapered cannon tracers, and target-positioned ricochet/penetration hit audio

- **HUD, Placement & Options Overhaul (`v0.95.1`):** Live-switchable **CoH3-style Compact HUD layout** (`Classic` | `Compact`), **USF Pathfinder Radio Beacon 3D placement ghost** (35 m reinforce + 15 m detection rings), independent **Music / Voice / SFX** volume sliders, live **Brightness (Gamma) / Contrast / Saturation** & **Colorblind Palette** controls, clean **Tabbed Options** (`Gameplay` · `Graphics` · `Audio` · `Profile`), and retail green-crater rarity (heavy bombs, demo charges & crashed aircraft only; howitzers/rockets dig yellow cover)
- **Battlefield Cover, Parity & Fair Play (`v0.95.0`):** Dynamic yellow/green cover craters & smoking crashed aircraft wrecks, retail barbed-wire hard-blocking infantry (`BUG-685`), crisp **`1024×1024` High / 4K minimap** (`BUG-671`), deterministic **Replay Fair-Play Auditor** (`poz2 audit-replay` + Replay Studio UI), Ed25519 proof-of-key `/link`, reserved `"Commander"`, IPv4/IPv6 GeoIP, and Windows `.zip` + `SHA256SUMS` + SignPath CI workflow
- **3× FPS Boost, Building FOW, Ice & Wrecks (`v0.94.1`):** Fixed Bevy compute-worker thrashing (~55–64 FPS → ~160 FPS at 4K High), hidden unexplored enemy bases + last-seen FOW ghosts, dark translucent river ice + ice-sinking fix, richer damaged tank wrecks & ammo cook-off VFX, physical USF Weapon Racks, USF Vehicle Crew XP transfer & AI self-repair, Major rally beacon ghost, retreating `!` glow, clickable allied squads, 6.0 m Soviet sandbags, war-like beveled Main Menu buttons, and embedded Windows `.ico` + `VERSIONINFO`
- **Multiplayer Playtest Overhaul & Lighting (`v0.94.0`):** Balanced ACES lighting & SSAO contact shadows, 6-char P2P room codes + `arboard` clipboard, 5s start countdown with any-player cancel, guest self-faction + Switch Team + randomized map sides + exclusive synced start pins, first-launch Profile Setup + full CoH2 standings/recent matches import on `poz2.org`, public Ed25519-signed `poz2.org` auto-updates + canonical tree stamps, and 40+ combat/audio/VFX playtest fixes
- **Previous Highlights (`v0.85`–`v0.93.1`):** 30s Automatch staging room, Steam OpenID identity & Global ELO, clickable `coh2stats`-style Player Cards, Automatch vs. AI, scoped Team/All chat, anti-tamper stats hashing, garrison window firing cap, sniper 1-shot kills, M5 Quad .50 & Schwerer Panzer HQ AA flak, moving recon/smoke flights, Native Sandbox & DPS Inspector, Co-op Wave Defense, Replay Studio, Live Encyclopedia, Colorblind Palettes, 25 WWII General AI Personas, and Built-In Asset Packer

---

## Next Up — `v0.96.1` / `v0.97.0` (Behavioral Parity Engine, Contextual Grid Hotkeys & AI Honing)

- **Laws of Physics & Faction-by-Faction Behavioral Parity Audits:** Automated live-execution combat & ability bench across all 5 factions (Soviets, Wehrmacht, OKW, US Forces, British Forces) to lock in a frozen 1:1 Classic CoH2 Parity baseline ("Phoenix Patch")
- **True Contextual Unit-Grid Hotkeys:** Per-unit command-card `Q/W/E/R`, `A/S/D/F`, `Z/X/C/V` grid mapping alongside the WASD-camera preset
- **AI Honing & Packaged Decision Model ([findings](docs/plans/ai-honing-findings.md), [plan](docs/plans/neural-decision-ai-plan.md)):** Base reinforcement turnover, infantry-screened HMG objective sharing, proactive Soviet mortar flares & recon flights, crater-camo ambush combos, and deterministic pure-Rust strategic decision modeling
- **Code Signing ([plan](docs/plans/windows-code-signing-plan.md)):** Reapply to SignPath Foundation as GitHub/community traction grows (or evaluate Azure Trusted Signing), activating our ready-to-go GitHub Actions signing workflow
- **Future Optional "POZ2 Evolved" Ruleset & Original Music ([ideas](docs/plans/future-balance-mod-ideas.md)):** Optional original WWII orchestral soundtrack pack, CoH3-style branching Battlegroups, heavy-crush tanks overrunning AT guns, and community-authored factions alongside Classic CoH2 Parity

---

## Toward `v1.0.0` & Beyond

- **Visual & Animation Parity:** Further ragdoll, destruction, snow/mud deformation, and crew animation polish
- **Modding & Optional Cosmetics:** Custom-faction lobby & build-menu wiring so modded factions/squads are playable end-to-end; optional client-side cosmetics (off by default)
- **Known Architecture Tradeoff (Pure Lockstep & Fog of War):** Like retail CoH2, StarCraft II, and AoE, POZ2 uses deterministic lockstep, which stops unit-stat tampering (via `state_hash` + `stats_hash`) but cannot cryptographically prevent client-side Fog-of-War maphacks because every peer simulates the full battlefield locally. Closing that would require a server-authoritative, fog-filtered simulation architecture — not currently committed to the roadmap, though replay-based fair-play auditing is planned.

---

## Want to Contribute?

Great starting areas for new contributors:
- **Playtesting & Bug Reports:** Test 1v1–4v4 skirmishes, Automatch, P2P room codes, and Windows↔Linux crossplay; attach `crash.log` / `poz2.log` to issues.
- **Render / Shaders (`crates/poz2-render`):** Bevy 0.20 / WESL terrain, lighting, SSAO, VFX, and HUD polish.
- **Simulation & AI (`crates/poz2-sim`):** Pure Rust with zero Bevy dependency and fast unit tests + headless soak tests.
- **Networking & Replays (`crates/poz2-net`, `crates/poz2-replay`):** Lockstep protocol, matchmaker, and `.pz2rec` auditing/scrubbing.
