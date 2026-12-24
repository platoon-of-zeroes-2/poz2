# Milestone 9 — JD playtest batch (after `eabb663`)

Hand-off plan for the next agents. JD tested Milestone 8B (`eabb663`) on a 4K
monitor playing Soviet vs Wehrmacht on Langres and reported the 24 items below.
Nothing in this list has been started.

## Ground rules (read first)

- Repo: `<checkout>`, branch `main`. Rust + Bevy 0.15. Never commit
  Relic files. Retail data comes live from the Steam install via the VFS.
- **Source of truth is the retail game files**, not guesses. JD is explicit: fix
  for *all five factions and every unit*, not only the Soviet units he used.
  If the sim lacks a mechanic, show it as unavailable. Never invent an effect.
- Retail lookups: `./target/release/poz2 ls --limit 5000 <query>` lists VFS
  paths in about 100 ms. Decompiled specs and catalogs (outside git):
  `~/data-home/ai-data/poz2-research/`. The ones that matter here
  are `commanders-catalog.json`, `bulletins-catalog.json`,
  `commanders-and-bulletins.md`, `construction-menus.md`, `ai-and-weapons-spec.md`,
  `garrison-spec.md`, `terrain-and-foliage-spec.md`, `vehicles-buildings-vfx-spec.md`
  and `frontend-menus-spec.md`.
- Bevy limits: at most 16 system params (use `#[derive(SystemParam)]`), disjoint
  `Without<>` filters on queries over the same component, never a mesh with joint
  indices unless it is skinned.
- **Verify before you commit:**
  1. `RUSTFLAGS="-D warnings" cargo test --workspace` passes with 0 warnings
     (210 tests at `eabb663`).
  2. `cargo build --release --bin poz2 --bin poz2-client` builds.
  3. `./target/release/poz2 sim-bench langres --ticks 2400 --verify-determinism`
     reports PASS.
  4. `timeout 8s ./target/release/poz2-client --map langres` shows no
     panic or error.
- Big files: `gui.rs` (8.9k lines), `lib.rs` sim (15k), `lobby.rs` (6.1k),
  `main.rs` (6.6k). Grep, don't read whole files.
- Split work by file to avoid conflicts: lanes A–F below each own distinct files.

## Lane A — Sim: units, upgrades, bulletins (`poz2-sim`: `lib.rs`, `protocol.rs`, `stats.rs`)

1. **Real bulletins.** Soviet bulletins (all factions, really) are still "guessed".
   The lobby chips show this build's 12 legacy `IntelBulletinId`
   effects ("+12% Build", "+5% Inf", "+6% Inf HP"), not retail rows.
   - Read `stats::decode_retail_bulletins` (`stats.rs:4685`),
     `RETAIL_BULLETINS` (`protocol.rs:1404`) and `UnitBulletinMods`
     (`protocol.rs:2316`).
   - Default loadouts and the picker must use retail rows only. Retire the legacy
     `IntelBulletinId` from the UI, or map each legacy id to its exact retail row.
   - Check every faction's list against `bulletins-catalog.json`
     (335 equippable bulletins).
2. **Squad special upgrades per retail `upgrade_ext`.** Read each squad's
   `sbps` and its `upgrade_ext` / ability list. Examples:
   - Penals get PTRS.
   - Guards get the DP-28 LMG, and their default PTRS must show.
   - Engineers get the flamethrower and minesweeper.
   - German equivalents: Pioneer sweeper/flamethrower, Grenadier MG42, and so on.
   Expose these as `SquadUpgrade` variants with costs from the RGD.
3. **HQ medic upgrade.** Add the retail HQ healing upgrade for each faction.
   Soviet: "Field Medics" on the HQ. Others follow their `ebps` upgrades.
4. **Training progress data.** Make sure each building's `production_queue`
   exposes `remaining_secs` / `total_secs` for the UI. Cancelling a queued slot
   already gives a full refund (`SimCommand::CancelProduction`).
5. **MG42 not suppressing.** Check the Wehrmacht MG42 suppression values from
   `weapons.json` / the RGD and the suppression path for team-weapon squads.
   Add a test where a deployed MG42 suppresses a conscript squad.
6. **Crush rules.** Only heavy armor crushes: `is_heavy_armor()` for
   medium/heavy tanks. T-70, M3, M5, SU-76, 222 and 251 must **not** crush.
   Improve infantry dodge: start earlier (about 10 m), predict the tank's path,
   sidestep away from the tank's heading, and lock the dodge for a short
   cooldown so squads don't jitter.
7. **Veterancy gain.** Units don't gain vet. Audit XP credit on kills and
   damage (vehicles included) against the retail `veterancy_ext` thresholds.
   Add a test.
8. **Sniper stealth.** Add camouflage when stationary and not firing (retail
   sniper `ability`/`modifiers`): hidden from enemy vision unless detected
   within a short radius. Revealed for a few seconds after a shot.
9. **Katyusha barrage.** It needs a wind-up (aim/raise time), a rocket salvo
   (N rockets staggered in time, per the retail ability) and a cooldown exposed
   to the UI.
10. **Off-map vehicle arrival.** Vehicles from T3/T4 (and commander call-ins)
    spawn at the map-edge entry point for the player's base and drive to the
    rally point, as in retail.
11. **M3A1 transport.** Infantry can load into and unload from the M3 scout car
    (capacity per retail `transport_ext`), and it reinforces nearby squads if
    retail allows.
12. **HQ construction from the engineer.** Rebuilding or building an HQ is an
    engineer build-menu item, not a main-base button. Retail Soviet tier
    buildings are engineer-built too (see `construction-menus.md`).

## Lane B — Command card and HUD (`poz2-render/src/gui.rs`)

13. **Left special-upgrade slot is wrong for every unit** (screenshot: a
    medic-cross "R 24M" reinforce button shows both in the left slot and in
    the 4×3 grid).
    - The slot left of the grid must show the squad's retail special upgrade
      (Penals: PTRS; Engineers: flamethrower; Guards: DP-28; and so on), fed by
      Lane A item 2.
    - Reinforce stays a grid button. Upgrades must not appear in the grid.
14. **Training bar.** After buying a unit, the selected building shows its
    queue: icons and a progress bar on the first item. Clicking an icon cancels
    it (`CancelProduction`). Also show a small progress bar on the top-right
    roster/HQ for queued units.
15. **Grey out unaffordable items.** Production buttons, upgrades and
    especially commander abilities are greyed out, with the cost in red, when
    MP, munitions, fuel, CP or tech are not enough.
16. **Katyusha cooldown** shown on the barrage button: a radial or bar
    countdown.
17. **Kill counter** next to the vet stars on the unit card is still too far
    right. Move it so it sits right beside the stars.
18. **Top-right roster icons.** The Katyusha shows a mortar icon; map every new
    role to its retail `coh2ui.gfx` symbol. The Penal Battalion insignia is
    also wrong; use the retail squad symbol from its `sbps` `ui_ext`.
19. **HUD scale for 1080p through 4K.** The whole bottom bar is too small on
    4K. Use `UiScale` (or per-node scale) set from the primary window's
    physical height: 1.0 at 1080p, 2.0 at 2160p, clamped and linear in
    between. Make sure every click hit-test still matches the new scale
    (the minimap uses physical pixels; see `minimap.rs:660`).

## Lane C — Lobby (`poz2-render/src/lobby.rs`)

20. **Text overflow on loadout chips** (screenshot: "Guard Mot…", "Shock
    Rifl…", "+12% Buil…" cut off in the player card).
    - Use a wrapping, smaller font or two-line labels, and a hover tooltip with
      the full name and effect.
    - Swap bulletin chips to the retail rows from Lane A item 1.

## Lane D — World, input, minimap (`main.rs`, `input.rs`, `minimap.rs`, `fog.rs`)

21. **Building placement ghost.** While placing a building or defense, render
    a translucent ghost of the real `.rgm` (green when valid, red when invalid)
    at the cursor with the current rotation. Placement mode lives in
    `input.rs` (`PlacementMode`). Note that unit move ghosts were removed on
    purpose; keep those gone.
22. **Right-click on the minimap** issues a move, or a capture if a point is
    under the cursor, to the selected squads. The handler is
    `handle_minimap_interactions` (`minimap.rs:660`).
23. **Darker fog of war.** Raise `FOG_ALPHA` (currently 0.78 in `fog.rs`) to
    about 0.88 and darken `SHROUD_RGB`. Explored-but-unseen ground should be
    clearly darker than seen ground.

## Lane E — Models, audio, VFX (`units.rs`, `props.rs`, `audio.rs`, `main.rs` VFX)

24. **Wrong models and voices:**
    - The T-70M uses the T-34 mesh and the announcer calls it T-34. Select
      `t70` art by display name and map voice lines by retail `sbps`.
    - The M3A1 plays T-34 voice lines. It also has no visible guns and its gun
      makes no sound; check the mesh parts that get filtered out and attach
      the `.smf` for its weapon.
    - Guards use the Conscript model; use the retail Guards `.rgm`.
25. **Sniper.** The shot is too quiet: use the loud retail sniper-rifle `.smf`
    crack at high priority and volume. When the shot kills, spawn a blood-mist
    puff VFX at the killed model.
26. **Low trees and tall bushes** still have bad textures (houses are fine
    now). Audit `props.rs` foliage classification for the remaining blueprints
    on Langres: alpha cutout, mip bleed and normals. Compare against
    `terrain-and-foliage-spec.md`.

## Suggested order

Start Lane A items 1, 2 and 6 first (others depend on them). Then run Lanes B,
C, D and E in parallel, each in its own worktree. Commit each lane as one
`feat(m9-<lane>): …` commit after the four verification steps.
