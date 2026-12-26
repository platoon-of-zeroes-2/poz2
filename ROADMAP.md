# Platoon of Zeroes 2 — Roadmap

This roadmap tracks what is actively in development, what is queued next, and where community playtesters and contributors can jump in.

Have a bug report or idea? Open an issue on the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) (or click **Report Bug** inside the game's pause menu or lobby).

---

## Live Now — `v0.91.0` (Replay Studio, Co-op & Sandbox)

- **Native Sandbox ("CheatCommands") & Co-op Wave Defense:** Offline-only Sandbox (`sandbox.rs`, `sandbox_ui.rs`) with searchable all-faction unit spawner, instant Vet 0–5, heal/delete, resources, instant build/recharge, FOW toggle, enemy AI freeze/hold-fire, and a live **DPS / Penetration / Armor / Cover / TTK Inspector** (refused in multiplayer & replays). Plus **Co-op vs. AI Wave Defense** (`coop_waves.rs`, `coop_hud.rs`) with Standard/Hard/Brutal difficulty, Wave 5/10/20 or Endless victory, wave-clear bonuses, and top-center wave HUD banner
- **Replay Studio, Auto-Highlights & Smooth Spectator Catch-Up:** Background auto-highlight scanner (`poz2-replay/src/highlights.rs`) detecting squad wipes, medium/heavy tank kills, major barrages/airstrikes, and VP swings, rendered as color-coded clickable scrub-bar pips (`[` / `]` navigation) in Replay Studio (`replay_studio.rs`), plus replay/spectator-only **Cinematic Free-Cam** (`Ctrl+Shift+C`), clean HUD hide (`Ctrl+H`), one-click screenshot (`F12`) & clip capture (`Ctrl+F12`), and budgeted multi-frame delayed spectator catch-up (`tick_playout.rs`, `BUG-725` #1)
- **Live Unit & Commander Encyclopedia, Accessibility Palettes & Tactical Callout Log:** Browsable Main Menu compendium (`encyclopedia.rs`) reading 100% live from your local `ArmyStatsDb` (zero copyrighted stats in git) with DPS-over-range bars, armor vs. penetration tables, and Vet 1–5 breakdowns. Added 4 persisted **Colorblind Palettes** (`Default`, `Protanopia`, `Deuteranopia`, `Tritanopia`, `accessibility.rs`) for teams and cover (with distinct cover shapes & H/L/X cues), a FOW-safe clickable **Tactical Callout Log** (`callout_log.rs`, `J` / `LOG`), and WWII general names on the loading screen, in-game player list, and Tab overlay (`BUG-725` #2)
- **Modder Power Tools & Declarative Scenario Scripting:** `poz2 mod-check <path>` CLI validator (`mod_check.rs`), offline **Live Mod Hot-Reload** (`Ctrl+Shift+M`, `mod_hotreload.rs`), safe deterministic declarative TOML/JSON scenario scripting (`scenario_manifest.rs`, `scenario_script.rs`, example in `mods/examples/tournament-skirmish/`), plus `poz2-web/README.md` ladder docs and Windows `poz2.exe` CI packaging (`BUG-725` #3–#4)
- **Previous Highlights (`v0.85`–`v0.90`):** Arranged-team parties, persistent ELO ladder & `/ladder` web UI, anti-ghosting delayed live spectating (`LIVE -2m 00s`), spatial audio & tactical voice alerts, combat VFX/weather & ultrawide HUD, 25 WWII general AI personas & post-match AI Coach, community/Workshop `.sga` maps + `poz2 map-check` + map vetoes, built-in GUI Asset Packer (`34 GB → ~9.5 GB`), Linux/Windows packaging, Multiplayer Main Menu & wire-confidential lobby loadouts, Interactive Tactical Map (`Numpad 0`), In-Game Mod Manager & LAN sync, 2v2–4v4 Rejoin Fuzzer + 5 net fixes, Unorthodox AI, 100% domain codebase (`0` legacy `m*.rs` files), 62% RAM diet, Modern QoL + host purist override, and Ed25519-signed auto-updates

---

## Next Up (`v0.92.0` — Pre-1.0 Integrity, Anti-Tamper & Playtest Polish)

- **Anti-Tamper `ArmyStatsDb::content_hash()` Verification:** Deterministic SHA-256 fingerprint of loaded retail stats enforced in `poz2-server` Automatch (refusing tampered/corrupted `AttribArchive.sga` before queueing) and compared in LAN/P2P handshakes with a clear "Non-standard stats" warning badge in vanilla lobbies
- **Multi-Pack & Scenario Hash Hardening:** Include scenario scripts in mod `mod_set_hash`, sync chosen WWII general names to LAN guests, wire colorblind palettes into 3D ground sector borders (`fog.rs`), and fix flaky `a_delayed_spectator_sees_the_very_match_the_players_play` test (`BUG-726`)
- **Live Visual & Human Playtest Polish:** Visual pass across all new `v0.87`–`v0.91` screens (Main Menu, Match Room, Options, Mod Manager, Encyclopedia, Sandbox, Replay Studio, 4K/ultrawide HUD), audio mix tuning, and human 1v1–4v4 balance/edge-case fixes ahead of `v1.0.0`

---

## Want to Contribute?

Great starting areas for new contributors:
- **Playtesting & Bug Reports:** Test 1v1–4v4 skirmishes, P2P room codes, and Windows↔Linux crossplay; attach `crash.log` / `poz2.log` to issues.
- **Render / Shaders (`crates/poz2-render`):** Bevy 0.15 / WGSL terrain, lighting, VFX, and HUD polish.
- **Simulation & AI (`crates/poz2-sim`):** Pure Rust with zero Bevy dependency and fast unit tests + headless soak tests.
- **Networking & Replays (`crates/poz2-net`, `crates/poz2-replay`):** Lockstep protocol, matchmaker, and `.pz2rec` scrubbing.
