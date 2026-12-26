# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.92.0` (Pre-1.0 Integrity & Anti-Tamper)

- **Anti-Tamper `ArmyStatsDb::content_hash()` Verification:** Deterministic 64-hex SHA-256 fingerprint over all loaded gameplay stats (`stats_hash.rs`, verified bit-identical between Linux native and Windows MSVC builds) + `poz2 stats --hash`. `poz2-server` strictly enforces the official vanilla retail hash (`--expected-stats-hash` / `--allow-any-stats`) before players can enter ranked Automatch or Automatch parties, custom server sessions verify peer parity, LAN/P2P handshakes refuse mismatched stats at the lobby door with short hashes & likely causes, and vanilla lobbies display a clear amber **"NON-STANDARD STATS"** warning badge whenever any peer (including the host) runs non-standard stats
- **Scenario Hash Integrity, 3D Colorblind Borders & LAN General Sync (`BUG-726`):** Scenario scripts (`scenarios/*.toml` / `*.json`) are now deterministically hashed into `ModPack::content_hash` and `mod_set_hash` (`mod_manifest.rs`), 3D ground sector borders in `fog.rs` follow all 4 colorblind palettes live, LAN guests receive the host's chosen WWII General AI persona names & identical Random General draw, the flaky delayed-spectator test is fixed (10/10 pass), and the Sandbox UI cleanly hides its entire lobby row in networked matches and switches to a tabbed layout at 150%–175% HUD scale clear of the Large minimap
- **Honest Status Overview (`README.md`):** Added a clear **"What's Working vs. What's Missing"** table at the top of `README.md` with transparent from-scratch engine wording
- **Previous Highlights (`v0.85`–`v0.91`):** Native Sandbox ("CheatCommands" + live DPS/Penetration/TTK Inspector), Co-op Wave Defense, Replay Studio with Auto-Highlights & Cinematic Free-Cam, Live Unit/Commander Encyclopedia, Colorblind Palettes & Tactical Callout Log, `poz2 mod-check`, Live Mod Hot-Reload & Declarative Scenario Scripting, Arranged-Team Parties, Persistent ELO Ladder & `/ladder` web UI, Anti-Ghosting Delayed Live Spectating (`LIVE -2m 00s`), Spatial Audio & VFX/Weather, Ultrawide/4K HUD, 25 WWII General AI Personas & Post-Match AI Coach, Community/Workshop `.sga` Maps + GUI Asset Packer (`34 GB → ~9.5 GB`), Multiplayer Main Menu & Wire-Confidential Loadouts, Interactive Tactical Map, 2v2–4v4 Rejoin Fuzzer + 5 Net Fixes, Unorthodox AI, 100% Domain Codebase (`0` legacy `m*.rs` files), 62% RAM Diet, Modern QoL + Host Purist Override, and Ed25519-Signed Auto-Updates

---

## Next Up (`v1.0.0` — Live Playtest Polish & Stable Release)

- **Live Human Playtest & Visual Sign-Off:** Hands-on visual, audio, and 1v1–4v4 human match verification across all `v0.87`–`v0.92` screens (Main Menu, Parties/Ladder, Match Room, Mod Manager, Encyclopedia, Sandbox, Replay Studio, 4K/ultrawide HUD, and Windows/Linux packages)
- **Visual & Animation Parity Polish:** Further animation/shader polish, ragdoll/debris refinements, and edge-case fixes surfaced by community playtesters
- **Known Architecture Tradeoff (Pure Lockstep & Fog of War):** Like retail CoH2, StarCraft II, and AoE, POZ2 uses deterministic lockstep, which stops unit-stat tampering (via `state_hash` + `stats_hash`) but cannot cryptographically prevent client-side Fog-of-War maphacks because every peer simulates the full battlefield locally. Closing that would require a server-authoritative, fog-filtered simulation architecture — not currently committed to the roadmap, though replay-based checks or future exploration remain open.
- **Post-1.0 Ideas:** Custom-faction build-menu hooks and additional modding ergonomics

---

## Want to Contribute?

Great starting areas for new contributors:
- **Playtesting & Bug Reports:** Test 1v1–4v4 skirmishes, P2P room codes, and Windows↔Linux crossplay; attach `crash.log` / `poz2.log` to issues.
- **Render / Shaders (`crates/poz2-render`):** Bevy 0.15 / WGSL terrain, lighting, VFX, and HUD polish.
- **Simulation & AI (`crates/poz2-sim`):** Pure Rust with zero Bevy dependency and fast unit tests + headless soak tests.
- **Networking & Replays (`crates/poz2-net`, `crates/poz2-replay`):** Lockstep protocol, matchmaker, and `.pz2rec` scrubbing.
