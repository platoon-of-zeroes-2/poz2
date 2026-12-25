# Unit Stats & Combat Mechanics

This guide explains **where unit stats come from** in Platoon of Zeroes 2, **how to inspect every unit's live stats locally**, and **how the simulation turns those stats into combat outcomes**.

---

## 1. Where Unit Stats Come From (Clean-Room Rule)

POZ2 **does not ship a static database of copyrighted *Company of Heroes 2* numbers**. At startup, the engine reads your local, legally owned *Company of Heroes 2* installation directly from `AttribArchive.sga` (`.rgd` binary tables) and `RelicCoH2.English.ucs` (localized names) via `poz2-vfs` and `poz2-rgd`.

- **Live matches & client:** Every squad, weapon, vehicle, building, upgrade, veterancy rank, commander ability, and state modifier is decoded at runtime into `ArmyStatsDb` inside [`crates/poz2-sim/src/stats.rs`](../crates/poz2-sim/src/stats.rs).
- **Offline unit tests:** When CoH2 is not installed (for example in CI), `poz2-sim` falls back to compact offline tables in [`crates/poz2-sim/src/stats.rs`](../crates/poz2-sim/src/stats.rs) so deterministic tests still run everywhere.

---

## 2. Viewing All Live Unit Stats Locally

If you have *Company of Heroes 2* installed, you can print the live-decoded database directly from the CLI:

```bash
# A quick look: core Soviet and Wehrmacht units, squad abilities and the base Soviet commanders
cargo run --release -p poz2-cli -- stats

# Every playable squad of all 5 factions, as GitHub-flavored Markdown tables
cargo run --release -p poz2-cli -- stats --markdown

# One or a few units, from any faction
cargo run --release -p poz2-cli -- stats --unit grenadier
```

Or using a downloaded release binary:

```bash
./poz2 stats
./poz2 stats --markdown
./poz2 stats --unit <name>
```

### `poz2 stats --markdown`

Prints a section for each faction with five tables:

| Table | Columns |
| --- | --- |
| Squads | Blueprint, the role the simulation plays it as, models, manpower / munitions / fuel cost, population, build time, reinforce cost and time |
| HP, armor and ranges | HP per model and per squad, front and rear armor, target size, speed, sight, weapon range |
| Weapons | Primary weapon, weapons some of the squad's soldiers carry, and further vehicle mounts: damage, range, accuracy, penetration, cooldown, reload, moving accuracy, suppression, blast radius |
| Veterancy | XP and bonuses of each rank |
| Commanders | Every commander's five abilities: command points, cost and recharge |

Three values in one cell are near / mid / far. A squad this build could not read from your install is marked `(offline fallback)`.

### `poz2 stats --unit <name>`

Keeps only the units whose name or retail blueprint contains `<name>`; upper and lower case are the same. It prints a few lines per unit, or the same tables as above together with `--markdown` (the commander table then lists only the abilities that call the unit in). It ends with an error when nothing matches.

```bash
./poz2 stats --unit "panzer iv"
./poz2 stats --unit conscript_squad --markdown
```

> **Keep the output out of the repository.** Both commands only print to the terminal. If you save the output, save it outside your checkout: the numbers belong to the game, and this repository never carries them.

---

## 3. Core Stat Categories

All simulation state ticks deterministically at **8 Hz** (`SIM_TICK_HZ = 8`, `SIM_DT = 0.125 s`) in [`crates/poz2-sim/src/lib.rs`](../crates/poz2-sim/src/lib.rs).

### Squads & Entities
Decoded from `sbps/` (squad blueprints) and `ebps/` (entity blueprints) in [`crates/poz2-sim/src/stats.rs`](../crates/poz2-sim/src/stats.rs):
- **Squad size & model HP:** Number of soldiers (or 1 for vehicles), hitpoints per model, reinforce cost, and reinforce time.
- **Economy & timing:** Manpower / Munitions / Fuel cost, population cap, build time, and tech-tier requirements ([`crates/poz2-sim/src/base_tech.rs`](../crates/poz2-sim/src/base_tech.rs)).
- **Sight & camouflage:** Base sight radius, camouflage detection radius, and Fog-of-War linger rules ([`crates/poz2-sim/src/retail_mechanics.rs`](../crates/poz2-sim/src/retail_mechanics.rs)).
- **Mobility:** Max speed, acceleration/deceleration, turn rate, reverse behavior, and vehicle crushing rules ([`crates/poz2-sim/src/movement_rules.rs`](../crates/poz2-sim/src/movement_rules.rs)).
- **Armor & target size:** Front/rear armor for vehicles, target size (received-accuracy scalar) for infantry and vehicles.

### Weapons & Ballistics
Decoded from `weapon/` blueprints in [`crates/poz2-sim/src/stats.rs`](../crates/poz2-sim/src/stats.rs):
- **Range bands (`near` / `mid` / `far`):** Accuracy, penetration, burst duration, rate of fire, and cooldown interpolate across distance bands.
- **Damage & AoE:** Per-round damage, area-of-effect splash radii (`near` / `mid` / `far`), distance falloff, and scatter.
- **Direct vs. indirect fire:** Line-of-sight checks, hedgerow/cover blocking, mortar/artillery flight times, creeping barrages, and delayed fuses.
- **Weapon kits & slot upgrades:** Slot-item weapons (BARs, Bazookas, Brens, PIATs, Panzerschrecks, LMGs, flamethrowers) and weapon drops/pickups ([`crates/poz2-sim/src/squad_kits.rs`](../crates/poz2-sim/src/squad_kits.rs)).

### Cover, Garrison & Suppression
- **Cover types:** Heavy (green), Light (yellow), Negative (red, e.g., roads/water), and Open ground — each applies directional received-accuracy, received-damage, and suppression multipliers.
- **Buildings & garrisons:** Garrison damage reduction, firing ports, flame-weapon vulnerability, exit-door timing, and rubble behavior ([`crates/poz2-sim/src/building_fire.rs`](../crates/poz2-sim/src/building_fire.rs)).
- **Suppression & pinning:** Incoming suppression builds up to **Suppressed** (slowed movement, reduced accuracy) and **Pinned** (immobile), decaying when out of fire.

### State Modifiers (Live Passive & Action States)
Decoded from `AttribArchive.sga` and applied in `poz2-sim`:
- **Retreating:** Speed boost plus reduced received accuracy (different multipliers for line infantry vs. team-weapon crews vs. snipers).
- **Building / Repairing / Salvaging / Cutting wire:** Exposes squads to higher received accuracy and damage (with veterancy exceptions such as Vet 3 Pioneers / Combat Engineers and Vet 5 Sturmpioneers).
- **Moving while firing:** Moving accuracy and scatter penalties on infantry and vehicles.
- **Emplacements & team weapons:** Setup/teardown times, firing arcs, decrewing, and recrewing.

### Veterancy (`VetRankModifiers`)
Decoded from `squad_veterancy_ext` into `VetRankModifiers` in [`crates/poz2-sim/src/stats.rs`](../crates/poz2-sim/src/stats.rs):
- XP thresholds per rank (Vet 1–3 for Wehrmacht/Soviet/USF/UKF; Vet 1–5 for OKW).
- Per-rank bonuses to accuracy, received accuracy, received damage, damage, penetration, range, reload/cooldown, sight, speed, turret traverse, burst length, capture rate, and unlocked abilities.

### Commanders & Abilities
- Doctrine definitions, CP thresholds, munition costs, cooldowns, and call-in timings live in [`crates/poz2-sim/src/commander.rs`](../crates/poz2-sim/src/commander.rs), [`crates/poz2-sim/src/doctrine.rs`](../crates/poz2-sim/src/doctrine.rs), and [`crates/poz2-sim/src/doctrine_table.rs`](../crates/poz2-sim/src/doctrine_table.rs).

---

## 4. Where to Look in the Code

| Topic | Primary File(s) |
| --- | --- |
| Live `.rgd` stat loader, `ArmyStatsDb`, `VetRankModifiers`, offline fallback | [`crates/poz2-sim/src/stats.rs`](../crates/poz2-sim/src/stats.rs) |
| Core tick loop, combat resolution, damage & penetration | [`crates/poz2-sim/src/lib.rs`](../crates/poz2-sim/src/lib.rs) |
| Slot weapons & squad kits (BAR, Bren, PIAT, Panzerschreck, etc.) | [`crates/poz2-sim/src/squad_kits.rs`](../crates/poz2-sim/src/squad_kits.rs) |
| Tech trees, buildings, & upgrade costs | [`crates/poz2-sim/src/base_tech.rs`](../crates/poz2-sim/src/base_tech.rs) |
| Movement, turning, reversing & vehicle kinematics | [`crates/poz2-sim/src/movement_rules.rs`](../crates/poz2-sim/src/movement_rules.rs) |
| Base defenses, beacons, FOW linger & decrew rules | [`crates/poz2-sim/src/retail_mechanics.rs`](../crates/poz2-sim/src/retail_mechanics.rs) |
| Commanders & doctrine abilities | [`crates/poz2-sim/src/commander.rs`](../crates/poz2-sim/src/commander.rs), [`crates/poz2-sim/src/doctrine.rs`](../crates/poz2-sim/src/doctrine.rs) |
| CLI stat listing (`poz2 stats`, `--markdown`, `--unit`) | [`crates/poz2-cli/src/main.rs`](../crates/poz2-cli/src/main.rs), [`crates/poz2-cli/src/unit_stats.rs`](../crates/poz2-cli/src/unit_stats.rs) |

*(Note: Some mechanics added in earlier milestones still live in legacy `m*.rs` files inside `crates/poz2-sim/src/`; consolidating those into domain modules like `stats/` and `combat/` is tracked on [ROADMAP.md](../ROADMAP.md).)*
