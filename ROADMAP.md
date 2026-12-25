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

## In Progress (`v0.87.0`)

- **OKW Parity & AI Tuning:** Fix Raketenwerfer camo net & Vet 1 Kübelwagen 80 m minimap infantry detection, replay-informed forward OKW truck placement, leIG 18 positioning, and Kübelwagen scouting discipline
- **RAM & VRAM Diet:** Evict decoded CPU texture/mesh copies after GPU upload and bound SGA/art/audio caches so POZ2 runs comfortably on 16 GB RAM / 8 GB VRAM Windows & Linux PCs
- **Modern QoL & Advanced Match Settings:** Per-squad **Auto-Reinforce**, **Auto-Repair**, one-click right-click exit & `T` retreat directly from selected buildings, unit-bar position toggle, expanded numeric tooltips toggle, smart short-range reverse, and offline Tactical Pause — enabled by default per player, with a lobby **Advanced Match Settings** host toggle to force-disable QoL helpers for classic CoH2 purist / tournament lobbies
- **Domain-Oriented Codebase Refactor (Part 1) & `poz2 stats --markdown`:** Rename legacy `m*.rs` files across `poz2-cli`, `poz2-map`, `poz2-net`, and `poz2-replay` into domain modules, add `poz2 stats --markdown` / `--unit <name>`, and align `poz2-map` vehicle-wreck prop cover
- **Multi-Stage Tactical Micro AI Lab:** Fast deterministic skirmish harness covering early, mid, and late-game states (plus replay checkpoints) to benchmark and iterate AI micro in seconds

---

## Planned (`v0.88.0`)

- **Full Behavioral & Combat Parity Audit (Live `AttribArchive.sga`):** Automated end-to-end verification and fixes across all 5 factions for (1) every squad active ability & toggle (zero silent no-ops), (2) every commander ability, aura, recon, loiter & call-in (including exact **AT Overwatch** vision-dependent targeting and multi-vehicle fire distribution), (3) every vehicle's secondary/coax/hull/pintle MG mount, and (4) near/mid/far TTK & armor-penetration curves for core unit matchups — landed before AI tuning so the AI trains on 100% authentic mechanics
- **Armored, Late-Game & Team AI:** AEC light-armor hunting, AT-vehicle reserve discipline behind infantry screens, wounded tank frontal-reverse & repair cycling, early-only British UC gating, heavy TD defense, Priest creeping/shoot-and-scoot counter-arty, offset CAS recon + nearest-edge Stuka strafe, snare/ram + vision-maintained **AT Overwatch** (plus break-vision / drive-out counter-play), VP-desperation vs. patient 2-VP defense, Level 15–20 team radar/threat sharing, smart **AI intel-bulletin picks**, and **in-game counter-adaptation to enemy candidate commanders** (strictly after match lock-in)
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
