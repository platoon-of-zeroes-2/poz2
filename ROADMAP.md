# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.86.0` (Open Beta)

- Native 64-bit **Linux ↔ Windows** crossplay (Bevy 0.15 / wgpu Vulkan & DX12) with bit-identical 8 Hz lockstep simulation
- **Disconnect & Rejoin** live matches mid-game, plus **AI Copilot (`F11`)** handoff/takeback
- **Scrubbable `.pz2rec` replays** (with automatic `.oc2rec` read fallback) and **Resume Playing from Replay**
- **No-cheat Level 1–20 AI skill ladder** observing strictly through Fog of War across 1v1–4v4, with size-aware commanders/loadouts, adaptive build orders, and empirical tactical rules
- **Zero-port-forward P2P room codes** (`iroh`) + ~3 MB static dedicated server (`poz2-server`)
- **Full retail state-modifier parity** (building/repairing/salvaging vulnerability for engineers & line infantry, retreat multipliers, moving vehicle scatter, emplacement damage, US ambulance base fortification, passive sight/healing)
- **Tactical mechanics:** garrison exit-door bunching, barbed-wired doors trapping exits, AT gun Attack Ground hedgerow breaching, wreck-hull cover clamping, no non-retail `<40% HP` RNG Crew Shock, AT gun clear-ground setup, and medium/heavy tank rubble passability
- **Visuals, VFX & Fog of War:** enemy capture progress hidden in FOW, synced FOW illumination & unit visibility, Rails & Metal wall contact-shading fix, smooth per-frame vaulting, high-res mortar dirt clods & vehicle fire flipbooks, lugged terrain-conforming tread marks, and crumbling stone walls
- **`poz2 pack-assets <out-dir>`** CLI helper to extract a compact personal local asset folder (~9.5 GB vs ~34 GB) from your own legally owned Steam install
- All 5 factions, 44 ranked maps, retail artillery/call-in timings & audio, exact retail US/British base layouts, confidential Team Pick, optional Resource & Unit Transfers, remappable hotkeys, and Ed25519-signed auto-updates

---

## Up Next (`v0.87.0+`)

- **Armored & First-Medium-Tank Micro AI Lab + OKW Tuning:** Dedicated mid-game tank-micro test harness, AEC/anti-armor hunting discipline, AT-vehicle reserve positioning behind infantry, early-only Universal Carrier gating, medium-tank survival micro, and OKW 1v1–3v3 balance pass
- **Modern QoL & Advanced Match Settings:** CoH3-style quality-of-life helpers (per-squad **Auto-Reinforce**, **Auto-Repair**, one-click right-click exit & `T` retreat directly from selected buildings, unit-bar position toggle, expanded numeric tooltips toggle, optional smart short-range reverse, and offline Tactical Pause) — toggleable per player, with a lobby **Advanced Match Settings** host option to force-disable QoL helpers for classic CoH2 purist / tournament lobbies
- **Domain-Oriented Codebase Refactor:** Consolidate legacy milestone-named modules (`m*.rs`, `ai_m*.rs`) into clear domain modules (`stats/`, `combat/`, `garrison`, `cover`, `ai/tactics`, `render/vfx`, etc.) and add `poz2 stats --markdown` / `--unit` export flags so outside contributors can inspect stats and navigate the codebase intuitively; all new code follows domain naming from `v0.86.0` onward
- **RAM & VRAM Diet:** Reduce CPU/GPU memory footprint (evict decoded CPU texture copies after GPU upload, cap SGA/audio caches) so POZ2 runs comfortably on 16 GB RAM / 8 GB VRAM Windows & Linux machines
- **Community Playtest Polish:** Triage and fix Windows/Linux bugs, desync edge cases, `poz2-map` wreck-prop cover alignment, and UI/HUD retail parity items reported during the Open Beta

---

## Want to Contribute?

Great starting areas for new contributors:
- **Playtesting & Bug Reports:** Test 1v1–4v4 skirmishes, P2P room codes, and Windows↔Linux crossplay; attach `crash.log` / `poz2.log` to issues.
- **Render / Shaders (`crates/poz2-render`):** Bevy 0.15 / WGSL terrain, lighting, VFX, and HUD polish.
- **Simulation & AI (`crates/poz2-sim`):** Pure Rust with zero Bevy dependency and fast unit tests + headless soak tests.
- **Networking & Replays (`crates/poz2-net`, `crates/poz2-replay`):** Lockstep protocol, matchmaker, and `.pz2rec` scrubbing.
