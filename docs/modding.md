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
  watch a replay of a modded match. A match with a [scenario script](#6-scenario-scripts) or a
  [hot reload](#see-an-edit-in-a-running-match) is not recorded at all.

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

Three examples are ready to copy. Put one into your mods folder and change its `id`:

- [`mods/examples/fast-frontline`](../mods/examples/fast-frontline): a whole tuning mod to
  play and take apart. Quicker infantry and medium tanks, harder machine guns, and two new
  squads made from existing ones.
- [`mods/examples/sample-balance-mod`](../mods/examples/sample-balance-mod): the smallest use
  of every feature, with commander abilities and a custom faction.
- [`mods/examples/tournament-skirmish`](../mods/examples/tournament-skirmish): a scenario
  script with a banner, objectives, supplies, and reserves for both sides in sudden death.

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
  scenarios/        optional: scenario scripts, found by themselves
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

For the full report, check a pack's folder from the command line, or a folder with many packs:

```bash
poz2 mod-check path/to/my-mod
poz2 mod-check mods/examples
```

```text
MOD                  VERSION  SHA-256       OVERRIDES  NEW SQUADS  NEW FACTIONS  SCENARIOS  RESULT
fast-frontline       1.0.0    f6e92f068d1b  20         2           0             0          ok
sample-balance-mod   1.0.0    d2994cf8766f  3          2           1             0          ok
tournament-skirmish  1.0.0    8375b79363c3  0          1           0             1          ok
```

Under the table is each pack's whole content hash, what it changed, its scripts, and every
warning and error. The command ends with an error code when a pack is broken, so a build
script can use it. It checks the manifest, the packs it depends on (looked for beside it and in
your mods folder), every override, and every scenario script.

It applies each pack twice: to the stats of your installed game, and to the built-in ones the
engine uses without it. The installed game decides. A name only the built-in stats lack is a
warning. Without *Company of Heroes 2* there are only the built-in stats, which know fewer
weapons and squads.

Read the warnings too: they list entries that do nothing, such as `"+10%"` of zero.

Errors name the pack, the file and the field:

```text
my-mod/balance.toml: squads.riflmen: unknown squad 'riflmen'; did you mean 'riflemen_squad_mp'?
my-mod/balance.toml: squads.riflemen.models: 13 is out of range (1 to 12)
```

A pack with an error is refused as a whole. Nothing is half applied.

### See an edit in a running match

In an offline match, press **Ctrl+Shift+M**, or **Hot-Reload Mods** in the mod manager. The game
reads its own stats, the `tuning.json` mods and your active packs from disk again and puts the
result into the match.

- New squads get the new numbers. A squad on the field keeps those it came with.
- With a mistake in any file the match keeps its stats, and the message names the file and the
  field.
- Taking a squad out of a mod while one is on the field is refused.
- Packs are not turned on or off: only the active ones are read again.
- A scenario script keeps running as it was when the match started. Start the match again to
  try an edit to it.
- The match is no longer recorded as a replay.

In multiplayer and in replays it is refused, because the stats must stay the same there.

## 6. Scenario scripts

A scenario script gives a match its own events: reinforcements at a set time, supplies,
objectives, another way to win. It is a list of rules in a TOML or JSON file. It is data, not a
program: it can only do what is listed here.

Put scripts into the `scenarios` folder of a pack. Do not list them in the manifest. When an
offline match starts, the first script in your active packs that is made for its map and its
number of players runs. Packs are asked in load order, and the scripts of one pack in the order
of their file names.

```toml
format = 1                       # script format, always 1 for now
id = "night-drop"
name = "Night drop"
description = "What it does."    # optional
players = 2                      # optional: only in matches of two
maps = ["2p_my_map"]             # optional: only on these maps

[[rules]]
id = "start"
when = { on_tick = { tick = 8 } }
then = [
  { show_banner = { text = "Hold the bridge" } },
  { set_objective = { id = "bridge", text = "Hold the bridge" } },
]

[[rules]]
id = "help"
when = { on_vp_below = { team = 0, threshold = 100 } }
then = [{ spawn_squad = { player = 0, blueprint = "conscripts", x = -20, z = 5 } }]
```

A rule has one trigger in `when`:

| Trigger | Fires |
| --- | --- |
| `on_tick = { tick = 480 }` | once, at that tick. There are 8 ticks in a second |
| `on_interval = { every_ticks = 2400, max_fires = 4 }` | every so many ticks, at most so often |
| `on_sector_captured = { sector = "vp", team = 0 }` | once, when the team takes the sector |
| `on_squad_killed = { team = 1, min_count = 5 }` | once, when that team has **lost** so many squads |
| `on_vp_below = { team = 0, threshold = 100 }` | once, when the team has fewer victory points |

`sector` is `"vp"` for any victory point, `"vp2"` for the second one, or the number of a sector.

and a list of actions in `then`, done in order:

| Action | Does |
| --- | --- |
| `spawn_squad = { player = 0, blueprint = "conscripts", x = -20, z = 5 }` | brings in a squad, free of charge |
| `grant_resources = { player = 0, mp = 100, mun = 25, fuel = 10 }` | gives resources; leave out what you do not need |
| `show_banner = { text = "..." }` | shows a line at the top of the screen for a few seconds |
| `set_objective = { id = "bridge", text = "...", completed = true }` | adds an objective, or changes the one with this `id` |
| `declare_victory = { team = 0 }` | ends the match, unless it is already won |

- Teams are 0 and 1. Players count from 0.
- `x` and `z` are metres from the middle of the map. `poz2 map-check` prints a community map's
  bounds. On blocked ground the squad appears on the nearest open spot.
- `blueprint` is any squad an override file could name, one your pack adds included.
- The population cap holds: with no room for it, a squad does not arrive.
- Two rules that are due on the same tick run in the order of the file.

`poz2 mod-check` checks the format, every field and every squad name. Whether a sector or a spot
exists depends on the map, so that is checked when the match starts. A script that does not fit
is not used, and the message says why.

**Offline matches only, for now.** The engine runs a script the same way on every machine, and
its state is part of the match's state hash and its snapshots. But a script is not covered by
the pack's content hash, so a lobby could not tell that two players have different ones. LAN and
online matches therefore play without it. For the same reason a scripted match is not saved as
a replay. `poz2 mod-check` prints a SHA-256 for each script, to compare copies by hand.

## 7. Order, and playing together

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
hash, and the engine does not read them as part of the pack. Scenario scripts are the one
exception: they are read, but only for offline matches, and they are not in the hash either.

## 8. Clean-room rules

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
| Hot reload, starting a script, banner and objectives | [`crates/poz2-render/src/mod_hotreload.rs`](../crates/poz2-render/src/mod_hotreload.rs) |
| Scenario script format | [`crates/poz2-vfs/src/scenario_manifest.rs`](../crates/poz2-vfs/src/scenario_manifest.rs) |
| Scenario scripts in a match | [`crates/poz2-sim/src/scenario_script.rs`](../crates/poz2-sim/src/scenario_script.rs) |
| `poz2 mod-check` | [`crates/poz2-cli/src/mod_check.rs`](../crates/poz2-cli/src/mod_check.rs) |
| Mod check when a player joins (`ModSet`) | [`crates/poz2-net/src/protocol.rs`](../crates/poz2-net/src/protocol.rs) |
| Custom factions | [`crates/poz2-sim/src/custom_factions.rs`](../crates/poz2-sim/src/custom_factions.rs) |
