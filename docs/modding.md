# Native Mods & Custom Factions

A native POZ2 mod is a folder with a manifest and a few TOML or JSON files. It can change
squads, weapons and commander abilities, add new squads, and describe a whole new army, with
no Rust, no `.sga` archive and no game script.

You turn mods on in the game's own mod manager, for skirmishes and LAN matches. Three things
do not work yet:

- **New squads and custom factions cannot be picked in a match.** The engine knows them, but
  no building trains a new squad and the lobby lists only the five built-in armies (see
  [Custom factions](#4-custom-factions)). Changes to existing squads, weapons and abilities
  work everywhere.
- **Dedicated-server and online sessions are always vanilla.** They cannot compare mods
  between players yet, so your mods stay out of those matches.
- **A replay does not record its mods.** Turn on the same mods, in the same order, before you
  watch a replay of a modded match.

This is separate from the older `mod.json` / `tuning.json` mods and from `.sga` packs, which
keep working as before.

---

## Play with mods

### Install and turn on

1. Put the mod's folder into your mods folder ([the table below](#1-make-a-mod)). To try the
   system without installing anything, use **Fast Frontline**, which comes with the game's
   source in [`mods/examples/fast-frontline`](../mods/examples/fast-frontline).
2. Open the lobby and press **Mods**. If the game was already running, press
   **Rescan folders**.
3. Press **OFF** next to a pack to turn it on. Mods it depends on are turned on with it.
4. Start a skirmish. Each match reads the game's stats afresh, so turning a mod off gives you
   exactly the original game back in the next match.

The choice is kept in `mods_enabled.json`, next to `last_lobby.json` in your config folder
(`~/.config/poz2/` on Linux, `%APPDATA%\poz2\` on Windows).

### Order

Packs apply from top to bottom, and a later pack builds on what the earlier ones left. Use
**Up** and **Down** to change the order. A move that would put a mod before one it depends on
is refused, and turning a mod off also turns off the mods that need it.

A pack with a mistake shows the error in its row and cannot be turned on. It never affects
the other packs or the game.

### Multiplayer on a LAN

Every player needs the same mods, in the same versions and the same order.

1. The host turns on the mods, then presses Host. Once somebody has joined, the host's mods
   are fixed.
2. Everyone else installs the same pack folders and turns them on in the same order. The long
   code after **Mod set** at the top of the mod manager is the same on every machine when the
   sets match. Without mods it says `Vanilla`.
3. Join. The lobby's status line lists the host's mods for everyone.

A player whose set differs is turned away with both lists:

```text
mod mismatch: the host runs fast-frontline@1.0.0 (set 7ee55b5c) but you run Vanilla (no mods); enable the same mod versions in the same order under Mods, then join again
```

When both lists look the same and only the set code differs, somebody has edited their copy.
Copy the folder from the host again. The check does not cover the older `tuning.json` mods;
agree on those yourselves.

---

## 1. Make a mod

Two examples are ready to copy. Put one into your mods folder and change its `id`:

- [`mods/examples/fast-frontline`](../mods/examples/fast-frontline): a whole tuning mod to
  play and take apart. Quicker infantry and medium tanks, harder machine guns, and two new
  squads made from existing ones.
- [`mods/examples/sample-balance-mod`](../mods/examples/sample-balance-mod): the smallest use
  of every feature, with commander abilities and a custom faction.

| System | Mods folder |
| --- | --- |
| Linux | `~/.local/share/poz2/mods/` (or `$XDG_DATA_HOME/poz2/mods/`) |
| Windows | `%APPDATA%\poz2\mods\` |
| Anywhere | the folder in `POZ2_MODS_DIR`, when set |

On Linux `~/.config/poz2/mods/` works too, and so does a `mods` folder next to the program or
in the folder you start it from. When two folders hold a mod with the same `id`, your own mods
folder wins and the other copy is listed as an error.

Packs are found directly in each folder and one folder deeper (`mods/my-group/my-mod/`).

```text
my-mod/
  poz2-mod.toml     the manifest (or poz2-mod.json, not both)
  balance.toml      an override file, named in the manifest
```

`poz2-mod.toml`:

```toml
format = 1                  # manifest format, always 1 for now
id = "my-mod"               # lower-case letters, digits, '-' and '_'
name = "My Mod"
version = "1.0.0"           # three numbers
author = "You"              # optional
description = "What it does."   # optional
kind = "tuning"
dependencies = ["other-mod", { id = "big-mod", min_version = "1.2.0" }]   # optional
overrides = ["balance.toml"]
```

`kind` says what the pack may contain:

| Kind | Change squads, weapons, abilities | Add squads | Add factions |
| --- | --- | --- | --- |
| `balance` | yes | no | no |
| `tuning` | yes | yes | no |
| `faction` | yes | yes | yes, at least one |
| `map_pack` | yes, optional | yes | no |

## 2. Change numbers

Every number can be written in two ways:

- `cost_mp = 240` replaces the value.
- `cost_mp = "+10%"`, `"-25%"` or `"x1.5"` scales the value of the player's own game.

Prefer percentages. They stay right when the game's own numbers differ from what you
expected, and they keep the game's data out of your mod.

```toml
[squads.usf_riflemen]
cost_mp = "-5%"
sight = "+10%"

[squads.usf_riflemen.weapon]    # the main weapon of this squad only
cooldown_secs = "x0.95"
```

A squad is named by its blueprint id (the **Blueprint** column of `poz2 stats --markdown`,
read from your own install) or by a short name such as `usf_riflemen`, `german_grenadier` or
`panzer4`. A misspelt name is an error, with the closest match when there is one.

**Squad fields:** `display_name`, `help_text`, `brief_text`, `cost_mp`, `cost_mun`,
`cost_fuel`, `popcap`, `build_time_secs`, `reinforce_cost_mp`, `reinforce_time_secs`,
`models` (1 to 12), `hp_per_model`, `sight`, `speed`, `armor` (front and rear),
`armor_front`, `armor_rear`, `target_size`, `weapon`.

**Weapon fields:** `damage`, `range` (the bands keep their share of it), `range_near`,
`range_mid`, `range_far`, `accuracy` (all bands), `accuracy_near`, `accuracy_mid`,
`accuracy_far`, `moving_accuracy`, `penetration` (all bands), `penetration_near`,
`penetration_mid`, `penetration_far`, `cooldown_secs`, `reload_secs`, `mag_size`,
`suppression`, `aoe_radius`.

To change a weapon everywhere it appears (squads, vehicle mounts, upgrades, pickups), name
its weapon blueprint instead of a squad:

```toml
[weapons.some_weapon_id]
damage = "+10%"
```

**Commander abilities** take `display_name`, `description`, `cp_required`, `cost_mp`,
`cost_mun`, `cost_fuel` and `recharge_secs`. Name one by its ability file or by POZ2's own
name for it. A passive ability only has a `cp_required`.

```toml
[commander_abilities.SectorArtillery]
cp_required = 10
recharge_secs = "+25%"
```

Prices are rounded to whole numbers. How the numbers turn into combat is explained in
[unit-stats.md](unit-stats.md).

## 3. Add a squad

An entry with `base` is a new squad. It starts as a copy of the base, as your pack leaves the
base, and the other fields change the copy:

```toml
[squads.italy_bersaglieri_mp]
base = "german_grenadier"
display_name = "Bersaglieri"
models = 5
speed = "+8%"
```

The base may be another new squad. The copy keeps the base's abilities and upgrades. Things
the engine ties to one particular retail squad (intel bulletins, a few special rules, some
barrages) do not carry over; the copy then behaves like any squad of its role.

## 4. Custom factions

```toml
[factions.italy]
display_name = "Regio Esercito"
side = "axis"                          # or "allies"
base_faction = "german"                # soviet, german, aef, west_german, british
starting_engineer = "italy_guastatori_mp"
# starting_hq = "..."                  # default: the base faction's headquarters

[[factions.italy.roster]]
squad = "italy_bersaglieri_mp"
building = "barracks"                  # hq, barracks, support_depot, motor_pool, tank_depot

[[factions.italy.commanders]]          # optional: none means the base faction's
id = "italy_artillery_corps"
display_name = "Corps Artillery"
abilities = ["SectorArtillery", "ReconPlane"]   # 1 to 5
```

The engine keeps its five built-in armies. A custom faction names one of them as
`base_faction`, which lends it a tech tree, buildings, art and AI, and brings its own roster,
engineers and commanders.

Today a pack **registers** this description. The match can read it and field its squads, but
production buildings, the HUD, the lobby and the AI do not use it yet.

For engine contributors, the hooks are:

- `ArmyStatsDb::custom_faction(id)` and `ArmyStatsDb::custom_roster(id)`: the description
  and its blueprints, in roster order.
- `ArmyStatsDb::squad_blueprint(id)`: any squad, retail or modded, at its training price.
- `ArmyStatsDb::mods.added_squads`: the retail squad each new one descends from, for models,
  sounds and icons.
- `SimWorld::spawn_squad_by_id(player, id)`: field a squad for match set-up or tools.

## 5. Check your mod

The mod manager checks every installed pack against your game and shows the first error in
the pack's row. After an edit, press **Rescan folders**.

For the full report, from a checkout of this repository:

```bash
cargo test -p poz2-sim --lib check_my_mods -- --ignored --nocapture
```

It loads every pack in your mods folder and in the repository's `mods/`, applies each one
(with its dependencies) to the stats of your installed game, and prints what it changed. Read
the `warnings` too: they list entries that do nothing, such as `"+10%"` of zero. Without
*Company of Heroes 2* installed it uses the built-in test stats, which know fewer weapon ids.

Errors name the pack, the file and the field:

```text
mod 'my-mod': balance.toml: squads.riflmen: unknown squad 'riflmen'; did you mean 'riflemen_squad_mp'?
mod 'my-mod': balance.toml: squads.riflemen.models: 13 is out of range (1 to 12)
```

A pack with an error is refused as a whole. Nothing is half applied.

## 6. Order, and playing together

- **Between mods**, the load order is an explicit list. The first pack applies first, so a
  later one builds on it, and its `"+10%"` is ten percent of what the earlier one left. A
  dependency must come before the mod that needs it.
- **Inside one mod**, order never matters. Weapons change first, then squads, then new squads,
  abilities and factions. Two entries for the same thing are an error, not a race.

Matches run in lockstep, so every player needs the same mods in the same order. Each pack has
a SHA-256 **content hash** over its manifest and its override files, and `mod_set_hash` turns
a load order into one hash, which the lobby compares when somebody joins. Moving the folder, reordering the
`overrides` list or saving with Windows line ends does not change the hash. Any change to the
manifest's values or to an override file's text does, comments in an override file included.

Files the manifest does not list, such as a README or a map archive, are not covered by the
hash. The engine does not read them as part of the pack.

## 7. Clean-room rules

Mods in this repository follow the same rule as the code: no files, artwork, text or stat
tables taken from *Company of Heroes 2* ([CONTRIBUTING.md](../CONTRIBUTING.md)). Write your
own names and descriptions, use percentages where you can, and run
`./scripts/public-hygiene-check.sh` before you open a pull request.

---

## Where to look in the code

| Topic | File |
| --- | --- |
| Manifest, content hash, discovery, load order | [`crates/poz2-vfs/src/mod_manifest.rs`](../crates/poz2-vfs/src/mod_manifest.rs) |
| Overrides and new squads | [`crates/poz2-sim/src/mod_overrides.rs`](../crates/poz2-sim/src/mod_overrides.rs) |
| Mod manager, saved choice, match launch | [`crates/poz2-render/src/mod_manager.rs`](../crates/poz2-render/src/mod_manager.rs) |
| Mod check when a player joins (`ModSet`) | [`crates/poz2-net/src/protocol.rs`](../crates/poz2-net/src/protocol.rs) |
| Custom factions | [`crates/poz2-sim/src/custom_factions.rs`](../crates/poz2-sim/src/custom_factions.rs) |
