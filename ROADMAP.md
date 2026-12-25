# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.85.0` (Open Beta)

- Native 64-bit **Linux ↔ Windows** crossplay (Bevy 0.15 / wgpu Vulkan & DX12) with bit-identical 8 Hz lockstep simulation
- **Disconnect & Rejoin** live matches mid-game, plus **AI Copilot (`F11`)** handoff/takeback
- **Scrubbable replays** (forward & backward) and **Resume Playing from Replay**
- **No-cheat 20-level AI** observing strictly through Fog of War across 1v1–4v4
- **Zero-port-forward P2P room codes** (`iroh`) + ~3 MB static dedicated server (`poz2-server`)
- All 5 factions, 44 ranked maps, retail artillery/call-in timings & audio, exact retail US/British base layouts, confidential Team Pick, optional Resource & Unit Transfers, remappable hotkeys, and Ed25519-signed auto-updates

---

## In Progress (`v0.86.0` / `v0.87.0`)

### Simulation & Retail Mechanics
- [x] Full automated `AttribArchive.sga` state-modifier audit (building & repairing vulnerability for both engineers and line infantry, retreat multipliers, moving vehicle scatter, emplacement damage, passive sight/healing)
- [x] Garrison exit-door bunching & barbed-wired building doors trapping exits
- [x] AT gun Attack Ground (`G`-fire) hedgerow breaching & range enforcement
- [x] Live-client AI turn-cadence alignment, delayed mortar ground fuses, exact creeping-barrage previews, and off-screen corpse slot fixes
- [ ] Push infantry cover slots strictly outside rotated vehicle wreck hulls
- [ ] Remove non-retail routine `<40% HP` RNG Crew Shock roll (keep Crew Shock strictly on retail triggers like T-34 Ram / Target Weak Point)
- [ ] Prevent team weapons / AT guns from deploying clipped into buildings & audit destroyed-building tank passability
- [ ] Switch replay extension from `.oc2rec` to `.pz2rec` (with automatic read support for older `.oc2rec` files)
- [ ] Add `poz2 pack-assets <out-dir>` CLI helper to extract a compact personal local asset folder from your own legally owned Steam install to save disk space (personal local use only; never redistributed)

### Tactical AI & Balance
- [ ] True **Level 1–20 AI skill ladder** (lower levels make realistic human mistakes; high levels adapt builds and commanders to 1v1 / 2v2 / 3v3 / 4v4, map geometry, teammate synergy, and opponent faction)
- [ ] Elite CoH2 tactics & team play (camo/double-AT Hold-Fire ambushes, offset CAS recon + nearest-edge Stuka strafe, T-34 ram/snare + AT Overwatch, Priest creeping/shoot-and-scoot, smoke emplacement assaults, cover denial, tactical wire/mines, cloaked spotters & flares)
- [ ] Faction balance pass (1v1 USF & 4v4 UKF)

### Graphics, VFX & Fog of War
- [ ] Hide enemy capture-ring progress and capping alerts while a point is in Fog of War
- [ ] Synchronize visual FOW illumination with unit visibility so lit areas never hide non-camo units
- [ ] Fix Rails & Metal building/stone-wall shadow halo artifact
- [ ] Smooth 60 FPS infantry vault animation
- [ ] High-resolution mortar dirt impacts and burning vehicle fire VFX
- [ ] Textured, alpha-feathered vehicle tread marks
- [ ] Crumbling stone walls when crushed by vehicles

---

## Up Next (`v0.88.0+`)

- **Modern QoL & Advanced Match Settings:** CoH3-style quality-of-life helpers (per-squad **Auto-Reinforce**, **Auto-Repair**, one-click right-click exit & `T` retreat directly from selected buildings, unit-bar position toggle, expanded numeric tooltips toggle, optional smart short-range reverse, and offline Tactical Pause) — toggleable per player, with a lobby **Advanced Match Settings** host option to force-disable QoL helpers for classic CoH2 purist / tournament lobbies
- **Domain-Oriented Codebase Refactor:** Consolidate legacy milestone-named modules (`m*.rs`, `ai_m*.rs`) into clear domain modules (`stats/`, `combat/`, `garrison`, `cover`, `ai/tactics`, `render/vfx`, etc.) and add `poz2 stats --markdown` / `--unit` export flags so outside contributors can inspect stats and navigate the codebase intuitively; all new code follows domain naming from `v0.86.0` onward
- **Armored & First-Medium-Tank Micro AI Lab:** Dedicated mid-game tank-micro test harness, AEC/anti-armor hunting discipline, AT-vehicle reserve positioning behind infantry, early-only Universal Carrier gating, and medium-tank survival micro
- **RAM & VRAM Diet:** Reduce CPU/GPU memory footprint (evict decoded CPU texture copies after GPU upload, cap SGA/audio caches) so POZ2 runs comfortably on 16 GB RAM / 8 GB VRAM Windows & Linux machines
- **Community Playtest Polish:** Triage and fix Windows/Linux bugs, desync edge cases, and UI/HUD retail parity items reported during the Open Beta

---

## Want to Contribute?

Great starting areas for new contributors:
- **Playtesting & Bug Reports:** Test 1v1–4v4 skirmishes, P2P room codes, and Windows↔Linux crossplay; attach `crash.log` / `poz2.log` to issues.
- **Render / Shaders (`crates/poz2-render`):** Bevy 0.15 / WGSL terrain, lighting, VFX, and HUD polish.
- **Simulation & AI (`crates/poz2-sim`):** Pure Rust with zero Bevy dependency and fast unit tests + headless soak tests.
- **Networking & Replays (`crates/poz2-net`, `crates/poz2-replay`):** Lockstep protocol, matchmaker, and `.pz2rec` scrubbing.
