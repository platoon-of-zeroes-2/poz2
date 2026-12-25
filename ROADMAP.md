# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.88.0` (Open Beta)

- **100% Domain-Organized Codebase:** Zero legacy milestone-named (`m*.rs`) files remain across all 12 workspace crates — `poz2-sim` (`abilities/`, `base/`, `combat/`, `commanders/`, `construction/`, `cover/`, `garrison/`, `indirect/`, `movement/`, `squads/`, `vehicles/`, `visibility/`, `match_play/`, `snapshot/`) and `poz2-render` (`lobby/`, `gui/`, `audio/`, `props/`, `terrain/`, `battle_fx`, `tread_marks`, `wall_rubble`, `walk_motion`, `vehicle_meshes`) are organized cleanly by domain
- **17 Retail Behavioral & Playtest Parity Fixes (`BUG-681..696`, `BUG-710`):** Fixed Volksgrenadier Panzerfaust vs. SU-76M + all-faction AT snares & homing satchels (11-squad × 9-vehicle matrix), vehicle horizontal gun traverse arcs (Kübelwagen 30°, scout cars/halftracks 35°, hull/pintle MGs), OKW reinforced wire vs. Razor Wire, direct-fire building shot-blocking (PaK 43 keeps shoot-through), Rails & Metal railcar/large-prop infantry blocking across all 44 maps, garrisoned target focus, all 168 `slot_item` retail drop rates (StG 44/Thompson/PPSh/G43/minesweepers never drop), vision-dependent **AT Overwatch** with multi-vehicle fire rotation, 4 previously no-op command auras (Command P4, Command Panther, Commissar, Sherman Radio Net), wheeled-gun movement (`leIG 18`/Pack Howitzer/HM-120/Land Mattress), and fixed `BUG-710` where every `*_squad_mp` shot at airplanes
- **Armored, Late-Game & Team AI Overhaul (`BUG-697..709`):** Tank-destroyer reserve discipline & armor target priority (`td_reserve_discipline` survival **83% → 100%**, 8 → **0** tanks lost, trade `0.72 → 1.28`), AEC/Puma/Stuart/222 light-armor hunting, 160-HP AT-shot breakpoint touch repair & forward smoke/repair cycling, zero mid-game British Universal Carriers (`7 → 0`), Command P4/Commissar escort positioning, Hull-Down heavy-armor lockdown, vision-maintained AT Overwatch & leave-circle counter-play, idle weapon-team backline recapping, finish-the-decap stickiness, smart AI intel-bulletin picks (including Wehrmacht "Massacre"), and post-lock enemy candidate-commander counter-adaptation — cutting overall tank losses by **37%** across 1,248 Tactical Lab fights and beating `v0.87.0` AI in every mode (1v1–4v4)
- **Caster / Observer HUD, Loadouts Tab & Post-Match Graphs:** Tightrope-style replay/spectator overlay (`O`) with live production bars, resources, income, army value & kill/VP ticker (strictly FOW-isolated from live players), FOW-safe in-game Players/Loadouts tab (`L`), and 5 interactive post-match timeline charts
- **4K HUD Scaling, Low-Spec Graphics Presets & Visual/OKW UX Polish (`BUG-671..680`):** Auto-DPI 4K HUD scaling + HUD Scale slider (`75%–175%`) & Minimap Size option, **Low / High-Performance** graphics preset + FPS cap (`30/60/120/Unlimited`), OKW truck placement ghost with facing drag, tightened OKW HQ click-hitbox & sandbags, Flak 38 360° range circle, Kübelwagen 80 m minimap radar dots, tank impact hit-rock & turret-aligned firing recoil, overhead active-buff icons/timers + card tooltips, tripwire flare ground stake/ring, and folded HMG/mortar carry + 2-crew wheeled-gun trail pushing
- **Native Modding & Custom Faction Hooks:** Deterministic SHA-256 `poz2-mod.toml`/`.json` manifests + `mod_set_hash`, declarative squad/weapon/commander overrides (absolute or percentage-scaled), cloned custom squads, `CustomFactionRegistry`, clean-room sample balance & Italy stub mod (`mods/examples/sample-balance-mod/`), and `docs/modding.md`
- **Previous Highlights (`v0.85`–`v0.87`):** 62% RAM diet (`13.7 GB → 5.2 GB` peak load, `2.6 GB` in-match), Modern QoL + host purist override (Auto-Reinforce, Auto-Repair, one-click garrison exit/`T` retreat, bottom unit bar, offline Tactical Pause), `poz2 pack-assets`, `poz2 stats --markdown`, Linux↔Windows lockstep crossplay, Disconnect & Rejoin, AI Copilot (`F11`), scrubbable `.pz2rec` replays, and Ed25519-signed auto-updates

---

## In Progress (`v0.89.0`)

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
