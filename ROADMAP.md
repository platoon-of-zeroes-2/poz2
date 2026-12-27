# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is live now, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Use the [Bug Report Form](https://poz2.org/bugs), open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby), or drop by [Fluxer](https://fluxer.gg/FIZtK81A) / [Discord](https://discord.gg/UrXw6WAsKr).

---

## Live Now — `v0.95.2` (Tank Ricochet/Spark/Muzzle VFX, CoH3 Compact HUD, Options & Crater Cover)

- **Tank Impact, Ricochet & Muzzle Blast VFX (`v0.95.2`):** Glowing flying deflected shell ricochets with smoke/ember tails & directional spark fans, explosive penetration bursts + blast soot + cooling molten armor glow anchored to exact loaded hull meshes, twin muzzle-brake side gas jets + ground dust/snow shockwaves, glowing tapered cannon tracers, and target-positioned ricochet/penetration hit audio

- **HUD, Placement & Options Overhaul (`v0.95.1`):** Live-switchable **CoH3-style Compact HUD layout** (`Classic` | `Compact`), **USF Pathfinder Radio Beacon 3D placement ghost** (35 m reinforce + 15 m detection rings), independent **Music / Voice / SFX** volume sliders, live **Brightness (Gamma) / Contrast / Saturation** & **Colorblind Palette** controls, clean **Tabbed Options** (`Gameplay` · `Graphics` · `Audio` · `Profile`), and retail green-crater rarity (heavy bombs, demo charges & crashed aircraft only; howitzers/rockets dig yellow cover)
- **Battlefield Cover, Parity & Fair Play (`v0.95.0`):** Dynamic yellow/green cover craters & smoking crashed aircraft wrecks, retail barbed-wire hard-blocking infantry (`BUG-685`), crisp **`1024×1024` High / 4K minimap** (`BUG-671`), deterministic **Replay Fair-Play Auditor** (`poz2 audit-replay` + Replay Studio UI), Ed25519 proof-of-key `/link`, reserved `"Commander"`, IPv4/IPv6 GeoIP, and Windows `.zip` + `SHA256SUMS` + SignPath CI workflow
- **3× FPS Boost, Building FOW, Ice & Wrecks (`v0.94.1`):** Fixed Bevy compute-worker thrashing (~55–64 FPS → ~160 FPS at 4K High), hidden unexplored enemy bases + last-seen FOW ghosts, dark translucent river ice + ice-sinking fix, richer damaged tank wrecks & ammo cook-off VFX, physical USF Weapon Racks, USF Vehicle Crew XP transfer & AI self-repair, Major rally beacon ghost, retreating `!` glow, clickable allied squads, 6.0 m Soviet sandbags, war-like beveled Main Menu buttons, and embedded Windows `.ico` + `VERSIONINFO`
- **Multiplayer Playtest Overhaul & Lighting (`v0.94.0`):** Balanced ACES lighting & SSAO contact shadows, 6-char P2P room codes + `arboard` clipboard, 5s start countdown with any-player cancel, guest self-faction + Switch Team + randomized map sides + exclusive synced start pins, first-launch Profile Setup + full CoH2 standings/recent matches import on `poz2.org`, public Ed25519-signed `poz2.org` auto-updates + canonical tree stamps, and 40+ combat/audio/VFX playtest fixes
- **Previous Highlights (`v0.85`–`v0.93.1`):** 30s Automatch staging room, Steam OpenID identity & Global ELO, clickable `coh2stats`-style Player Cards, Automatch vs. AI, scoped Team/All chat, anti-tamper stats hashing, garrison window firing cap, sniper 1-shot kills, M5 Quad .50 & Schwerer Panzer HQ AA flak, moving recon/smoke flights, Native Sandbox & DPS Inspector, Co-op Wave Defense, Replay Studio, Live Encyclopedia, Colorblind Palettes, 25 WWII General AI Personas, and Built-In Asset Packer

---

## Next Up — `v0.96.0` (AI Honing, Code Signing & Playtest Polish)

- **AI Honing Pass (Queued — Findings Saved in [`docs/plans/ai-honing-findings.md`](docs/plans/ai-honing-findings.md)):** Base reinforcement turnover (stopping manpower-starved base crowding), infantry-screened HMG objective sharing, proactive Soviet mortar flares & recon flights, and `BUG-719` follow-ups
- **Code Signing ([plan](docs/plans/windows-code-signing-plan.md)):** Reapply to SignPath Foundation as GitHub/community traction grows (or evaluate Azure Trusted Signing), activating our ready-to-go GitHub Actions signing workflow
- **Future Optional "POZ2 Evolved" Ruleset ([ideas](docs/plans/future-balance-mod-ideas.md)):** Heavy-crush tanks overrunning AT guns and optional CoH3-style branching Battlegroups alongside Classic CoH2 Parity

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
