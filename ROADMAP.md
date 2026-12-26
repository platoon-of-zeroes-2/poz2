# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.89.0` (Open Beta)

- **Streamlined Multiplayer Main Menu, Confidential Loadouts & Interactive Tactical Map:** CoH2-familiar top-level Main Menu (`main_menu.rs`) leading directly to **Skirmish**, **Automatch** (1v1–4v4 queue with live timer, region/ping & loadout selector), **Custom Match Browser** (8s auto-refresh, search/filter, **Host Public / Private**), **Invite / Join by Room Code** (1-click Copy Code & Paste/Join), and a prominent **Rejoin Active Match** banner right on the Main Menu. Enemy factions, 3 commanders, and 3 intel bulletins are scrubbed on the wire in both `poz2-server` session lobbies and LAN/room-code lobbies until match start and revealed on the loading screen & in-game `L` Loadouts tab. Upgraded 1024×1024 interactive **Tactical Map** (`Numpad 0`) with direct select/move/attack-move/capture/retreat/reinforce/ability orders, `Ctrl+Numpad 1–4` saved cameras, double-tap control-group camera snap, visible shift-queued waypoints, and crisp idle-unit cycling
- **In-Game Native Mod Manager, Lockstep Mod Sync & Showcase Mod:** Full Bevy UI native Mod Manager (`mod_manager.rs`) accessible from the Main Menu & Lobby with pack discovery, enable/disable, dependency-checked load order, inline validation errors, combined SHA-256 `mod_set_hash`, and `mods_enabled.json` persistence. Wired cleanly into match startup after `apply_tuning_patch` (with vanilla restoration on lobby return), enforced over LAN multiplayer handshakes with human-readable mismatch refusal, and shipped with a deterministic playable showcase mod (`mods/examples/fast-frontline/`)
- **Hardened 2v2–4v4 Rejoin & Lockstep Reliability (`BUG-711..715`):** Automated 2v2–4v4 lockstep, disconnect/rejoin, AI Copilot (`F11`), and `.pz2rec` replay-resume stress fuzzer (`poz2 fuzz-rejoin`, verified across 72 matches, 1,737 drops/rejoins, 1,125 AI takeovers/handbacks, 325,200 bit-identical state hashes, and 144 live replay resumes). Found & fixed 5 real multiplayer bugs: compressed large 4v4 snapshots to fit well under the 16 MiB frame cap, stopped dropping late snapshots (worst-case rejoin cut from ~20s to 6.8s), fixed desync after host failover, cleared dead-host ticks from history, and eliminated a 5s host-leave stall
- **Maximum-Strength Unorthodox AI (12 New Level 15–20 Tactics):** Added 12 toggleable unorthodox CoH2 tactics (`ai_unorthodox.rs`, `ai_mortar_tricks.rs`, `ai_ambush_tactics.rs`, `ai_pincer.rs`) with paired Tactical Lab presets: mortar smoke cap-jamming (`+200 ± 32` value, `+29 ± 2` tickets, `0.86 → 1.06` trade), smoke + breach emplacement assaults (`+55 ± 18` value, fixing `BUG-716`), hunting AT Overwatch spotters (`+10 ± 2` tickets), 1-shell smoke cancel → HE, cover denial, trap barbed wire, stealth/camo hold-fire ambushes, double-AT synchronized volleys, cloaked spotters & flares, double-HE mortar volleys, flank pincer timing, and map-aware Panther vs. Elefant selection
- **Previous Highlights (`v0.85`–`v0.88`):** 100% domain-organized codebase (0 legacy `m*.rs` files across all 12 crates), 17 retail behavioral & playtest parity fixes (AT snares, vehicle traverse arcs, direct-fire building obstruction, railcar cover/blocking, 168 retail weapon-drop rates, vision-dependent AT Overwatch, command auras), Armored/Late-Game AI overhaul (−37% tank losses), Tightrope-style Caster HUD (`O`) & post-match graphs, 4K HUD scaling & Low-Spec presets, OKW truck placement ghost & folded team-weapon carry, 62% RAM diet (`13.7 GB → 5.2 GB` peak load), Modern QoL + host purist override, `poz2 pack-assets`, `poz2 stats --markdown`, Linux↔Windows crossplay, and Ed25519-signed auto-updates

---

## Next Up (`v0.90.0` — Release Candidate)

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
