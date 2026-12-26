# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.90.0` (Release Candidate)

- **Arranged-Team Parties, Persistent ELO Ladder & Delayed Live Spectating:** Form 2–4 player parties with a 6-character shareable code (`party_and_ladder.rs`) for guaranteed same-team 2v2–4v4 Automatch (rated by team average + 25 ELO per extra member, staying together post-match). `poz2-server` atomically persists ELO ratings and match history; `poz2-web` exposes rate-limited `/ladder`, `/api/ladder`, `/api/ladder/player`, and `/api/matches` alongside an in-game leaderboard & match-history panel. **Watch Live** joins active public matches with a strict 2-minute anti-ghosting delay (`--spectator-delay-secs`, 960 ticks) and opens the Caster HUD (`O`) with a `LIVE (-2m 00s)` badge
- **Spatial Audio, Tactical Voice Alerts, Combat VFX, Weather & Ultrawide HUD:** Live camera-yaw stereo panning on active sounds, 3-step distance treble rolloff (55/90/130 m), polyphony caps & anti-clipping barrage attenuation (`spatial_audio.rs`), prioritized off-screen tactical voice alert queue with 25-VP & critical-vehicle callouts (`voice_alerts.rs`), caliber-coded tracers, armor ricochet spark cones, FOW-safe muzzle flash lights, vehicle exhaust & progressive damage smoke, map lighting/snow/rain atmosphere (`weather_atmosphere.rs`), and centered 1440px-clamped ultrawide HUD verified from 720p through `3440×1440`, `5120×1440`, and 4K
- **25 Faction-Themed WWII General AI Personas, Skirmish Rules & AI Coach:** 25 curated historical WWII generals (5 per army: Zhukov, Rokossovsky, Chuikov, Konev, Vatutin; Guderian, Model, Kesselring, Manstein, Rommel; Patton, Bradley, Ridgway, Abrams, Collins; Manteuffel, Dietrich, Student, Brandenberger, Bayerlein; Montgomery, O'Connor, Slim, Hobart, Horrocks) with style tooltips, commander/build biases, deterministic Random General selection, and legacy replay-handle scrubbing (`ai_personas.rs`). Hardened classic skirmish rules (250/500/1000 VP, Annihilation same-tick tie fix, High Resources, Fixed/Random/Team Pick) and added a 6th post-game **AI Coach** tab (`ai_coach.rs`) with 3–6 timestamped `MVP` / `STRENGTH` / `IMPROVE` highlights
- **Community & Workshop Maps, GUI Asset Packer & Linux/Windows Packaging:** Auto-discovery & SHA-256 hashing of community/Workshop `.sga` maps (`community_maps.rs`, fuzz-hardened against corrupt files), `poz2 map-check` CLI validator, persistent per-queue Automatch map vetoes (`map_vetoes.json`, cap 3), reusable library + built-in **GUI Asset Packer** (`34 GB → ~9.5 GB`) right in First-Launch Setup (`asset_packer.rs`, `asset_packer_ui.rs`), and polished Linux/Windows distribution scripts (`scripts/package-linux.sh`, `scripts/package-windows.sh`, `packaging/windows/poz2.iss`, `docs/packaging.md`)
- **Previous Highlights (`v0.85`–`v0.89`):** Streamlined Multiplayer Main Menu & Interactive Tactical Map (`Numpad 0`), wire-enforced confidential lobby loadouts, In-Game Native Mod Manager & LAN `mod_set_hash` sync, 2v2–4v4 Rejoin/Lockstep Stress Fuzzer + 5 net fixes (`BUG-711..715`), 12 Level 15–20 Unorthodox AI tactics, 100% domain-organized codebase (0 legacy `m*.rs` files), 17 retail behavioral parity fixes, Armored/Late-Game AI overhaul (−37% tank losses), Tightrope-style Caster HUD (`O`) & post-match graphs, 4K HUD scaling & Low-Spec presets, 62% RAM diet (`13.7 GB → 5.2 GB` peak load), Modern QoL + host purist override, and Ed25519-signed auto-updates

---

## Next Up (`v0.91.0` — Replay Studio, Co-op & Sandbox)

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
