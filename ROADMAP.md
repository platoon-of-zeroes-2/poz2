# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.87.0` (Open Beta)

- **RAM & VRAM Diet + Map-Switch Stability:** Cut peak match-loading RAM by **62%** (13.7 GB → **5.2 GB** peak, **2.6 GB** in-match steady state) via streamed GPU texture uploads, audio clip deduplication, and 128 MB LRU ground-paint caching — plus fixed a crash when starting a second match / switching maps
- **Modern QoL & Advanced Match Settings (Host Override):** Deterministic per-squad **Auto-Reinforce** & **Auto-Repair** (right-click command tile to toggle, enabled by default with a lobby **Advanced Match Settings → Allow Modern QoL Helpers** switch so purist hosts can force-disable them across the match), **one-click garrison exit & `T` retreat**, **Unit Bar Position** (top-right / bottom), **Expanded Numeric Tooltips**, **Smart Short-Range Reverse**, and **Offline Tactical Pause**
- **OKW Parity & AI Improvements:** Fixed Raketenwerfer Vet 1 camo net (pins properly & toggles off cleanly) and Kübelwagen Vet 1 Detection Mode (80 m hidden-infantry radar), added forward Mechanized/Schwerer truck placement, deeper infantry-gun positioning, and Kübelwagen capping/scouting rules (1v1 OKW rubric up 42.3 → 46.1)
- **Multi-Stage Tactical Micro AI Lab:** 39 deterministic early/mid/late presets + `ReplayCheckpoint` (loads any `.pz2rec`/`.oc2rec` tick) running 312 fights in 34 seconds to benchmark armored & tactical AI micro
- **Domain Refactor (Part 1) & `poz2 stats --markdown`:** Zero legacy `m*.rs` files remaining in `poz2-cli`, `poz2-map`, `poz2-net`, and `poz2-replay`; added `poz2 stats --markdown` & `--unit <name>`; aligned `poz2-map` vehicle-wreck prop cover across 1,651 live props
- Native 64-bit **Linux ↔ Windows** crossplay (Bevy 0.15 / wgpu Vulkan & DX12), bit-identical 8 Hz lockstep, Disconnect & Rejoin, AI Copilot (`F11`), scrubbable `.pz2rec` replays, Level 1–20 no-cheat Fog-of-War AI, P2P room codes (`iroh`), dedicated server (`poz2-server`), `poz2 pack-assets`, full `AttribArchive.sga` state-modifier parity, and Ed25519-signed auto-updates

---

## In Progress (`v0.88.0`)

- **Full Behavioral, Combat & Playtest Parity Audit (Live `AttribArchive.sga`):** Automated end-to-end verification and fixes across all 5 factions for (1) every squad active ability & toggle (including **Volksgrenadier Panzerfaust / all AT snares vs. every vehicle class**, **For the Fatherland** / timed buffs, **Hull Down**, **Command P4 aura**, **OKW reinforced wire**), (2) every commander ability, aura, recon, loiter & call-in (including exact **AT Overwatch** vision-dependent targeting & multi-vehicle fire distribution), (3) every vehicle's secondary/coax/hull/pintle MG mount and **weapon horizontal traverse arcs** (Kübelwagen, casemate TDs, Ostwind hull MG, etc.), (4) **slot-item drop eligibility** (no dropping permanent STGs/Thompsons/PPShs/Minesweepers), (5) **direct-fire building shot-blocking**, **Rails & Metal flatbed train-car / prop infantry obstacle blocking**, **garrisoned squad target focus**, **OKW base Flak 38 360° rotation & naming**, and (6) near/mid/far TTK & armor-penetration curves for core unit matchups
- **Render, 4K HUD, Performance & Team-Weapon Polish:** **4K auto-DPI HUD scaling + HUD Scale slider & Minimap Size option**, **Low / High-Performance Graphics Preset + FPS cap** for budget hardware, **OKW truck placement ghost with facing drag**, **OKW HQ hitbox & sandbag alignment**, **Flak 38 360° range circle**, **Kübelwagen 80 m minimap contact dots**, **tank impact hit-rock / firing recoil**, **overhead active-buff icons & countdown timers**, **tripwire flare ground markers**, and **wheeled-gun & HMG pack-up/carry ground seating** (2 crewmen on trails, folded tripods)
- **Armored, Late-Game & Team AI:** AEC light-armor hunting, AT-vehicle reserve discipline behind infantry screens (SU-76M reserve + barrage, StuG/M10/Firefly/Jagdpanzer), wounded tank frontal-reverse & repair cycling, **160-HP AT-shot breakpoint touch repair**, early-only British UC gating, **Command P4 aura escort & Hull-Down Panther/Elefant siege**, Priest creeping/shoot-and-scoot counter-arty, offset CAS recon + nearest-edge Stuka strafe, snare/ram + vision-maintained **AT Overwatch**, safe backline recapping by idle weapon teams, finish-the-decap stickiness, VP-desperation vs. patient 2-VP defense, Level 15–20 team radar/threat sharing, smart **AI intel-bulletin picks**, and **in-game counter-adaptation to enemy candidate commanders**
- **Caster / Observer HUD, Player Loadouts Tab & Post-Match Graphs:** Live production, resource/income, army value, VP ticker, and kill/loss overlay for `.pz2rec` replays and spectating, an **in-game Players / Loadouts tab** showing each player's candidate commanders & bulletins, and end-of-match timeline & damage-efficiency charts
- **Native Modding & Custom Faction Hooks:** Clean data-driven JSON/TOML unit/weapon/commander/balance override layer, custom-faction extension hooks (paving the way for community additive faction mods), an example balance mod, and `docs/modding.md`
- **Domain-Oriented Codebase Refactor (Part 2):** Consolidate remaining legacy `m*.rs` modules in `poz2-sim` and `poz2-render` into clean domain directories (`stats/`, `combat/`, `garrison/`, `ai/`, `vfx/`, `hud/`, `terrain/`)

---

## Planned (`v0.89.0`)

- **Streamlined Multiplayer Main Menu, Confidential Loadouts & Tactical Map:** Intuitive top-level flow for **Skirmish**, **Automatch** (1v1–4v4 queue), **Custom Match Browser** (search/filter open lobbies + Host Public/Private), **Invite / Join by Room Code** (1-click copy/paste), a prominent **Rejoin Active Match** banner right on the Main Menu, **confidential lobby factions/commanders/bulletins** (teammate-visible only until revealed on the map loading screen), plus full interactive **Tactical Map (`Numpad 0` / `Tab`)** and control polish
- **Maximum-Strength Unorthodox AI:** Cover denial (blowing enemy-side VP cover), barbed-wiring enemy cover/doors/mine funnels, camo & double-AT hold-fire ambushes, cloaked spotters & mortar flares, smoke + flame/G-fire emplacement assaults, encirclement timing, and multi-front pressure
- **In-Game Mod Manager & Lockstep Mod Sync:** Enable/disable mods from the Main Menu & Lobby with multiplayer content-hash sync, plus a playable showcase/template mod
- **Rejoin / Lockstep Stress Fuzzer & Showcase Media:** Automated 2v2–4v4 disconnect/rejoin, AI Copilot handoff, and replay-resume fuzzing, plus fresh showcase battle captures

---

## Planned (`v0.90.0` — Release Candidate)

- **Ladder, Parties & Live Spectating:** Arranged-team party queue (invite friends before queueing 2v2–4v4 Automatch), persistent ELO leaderboards & match history on `poz2-server` / `poz2-web`, and delayed live spectating with the Caster HUD
- **Battlefield Atmosphere, Audio & Visual Polish:** Spatial directional audio, full tactical voice alerts, muzzle flashes, shell tracers, vehicle recoil/smoke, lighting/weather polish, and 1080p/1440p/4K ultrawide HUD scaling
- **Community & Workshop Maps Made Easy:** Auto-discover community/Workshop `.sga` maps, minimap & spawn previews, lobby map-hash validation, Automatch map vetoes, and `poz2 map-check`
- **Faction-Themed WWII General AI Personas & Skirmish Modes:** Distinct, curated AI personalities themed after historical WWII generals (matched to their tactical styles), classic skirmish rules (250/500/1000 VP, Annihilation, High Resources, Fixed/Random positions), and post-match "AI Coach" turning-point highlights
- **One-Click Installers & GUI Asset Packer:** Built-in GUI button for `poz2 pack-assets` (34 GB → ~9.5 GB) right in Settings / First-Launch Wizard, plus polished Linux & Windows desktop packaging

---

## Planned (`v0.91.0` — Replay Studio, Co-op & Sandbox)

- **Replay Studio & Auto-Highlights:** Automatic scrub-bar bookmarks for key moments (squad wipes, tank kills, big barrages, VP lead swings), free-cam / cinematic camera toggle, and one-click clip/screenshot capture
- **Native Sandbox ("CheatCommands" Practice Mode) & Co-op Modes:** Offline-only unit spawner, instant veterancy, FOW toggle, and live DPS/penetration inspector for testing matchups; plus Co-op vs. AI survival/wave defense challenges
- **In-Game Live Unit & Commander Encyclopedia:** Browsable Main Menu compendium reading live from your local `AttribArchive.sga` (zero copyrighted data in git) with DPS-over-range curves, armor vs. penetration tables, and Vet 1–5 breakdowns
- **Modder Power Tools & Scenario Scripting:** `poz2 mod-check`, live mod hot-reload into Sandbox mode, and deterministic scenario/skirmish scripting hooks for custom maps & community tournaments
- **Accessibility & Broad Platform Polish:** Colorblind-friendly team/cover palettes, UI scale slider (75%–150%), tactical callout log, and broad Linux/Windows hardware polish

---

## Want to Contribute?

Great starting areas for new contributors:
- **Playtesting & Bug Reports:** Test 1v1–4v4 skirmishes, P2P room codes, and Windows↔Linux crossplay; attach `crash.log` / `poz2.log` to issues.
- **Render / Shaders (`crates/poz2-render`):** Bevy 0.15 / WGSL terrain, lighting, VFX, and HUD polish.
- **Simulation & AI (`crates/poz2-sim`):** Pure Rust with zero Bevy dependency and fast unit tests + headless soak tests.
- **Networking & Replays (`crates/poz2-net`, `crates/poz2-replay`):** Lockstep protocol, matchmaker, and `.pz2rec` scrubbing.
