# Retail CoH2 auto-audit

This folder drives a scripted pass through a retail Company of Heroes 2 skirmish. The game's own SCAR console spawns the units, reads the terrain, and writes JSON into `warnings.log`. A small Linux script takes a screenshot whenever the match says the camera is ready, then files the numbers for POZ2.

Nothing in here launches Steam unless you pass `--launch`. A dry run only prints the plan.

Pictures and the JSON stay out of git:

`~/data-home/ai-data/poz2-captures/retail/`

## Two steps

Do this when you can leave the match on the 4K monitor. The screenshots grab the whole screen.

1. In Steam, set the Company of Heroes 2 launch option to `-dev`. Start a custom skirmish on Langreskaya as the faction you want to check, against an Easy opponent. Open the console with Ctrl+Shift+~ or Alt+Shift+~.

2. In a terminal, start the watcher, then paste the one console line it prints:

```bash
<checkout>/tools/retail-runner/run_retail_audit.sh --watch-log --faction british
```

```
dofile("Z:/<checkout>/tools/retail-runner/scar_auto_audit.scar")
```

`--faction` is `soviet`, `german`, `aef`, `west_german`, `british`, or `all`. Leave it off to showcase the faction you are playing. `all` lines up every faction on your start.

The watcher follows the Proton `warnings.log`, saves each PNG as the camera lands, and when the match prints `POZ2_AUDIT_DONE` it writes the JSON and refreshes the capture sheet. Ctrl+C stops the watch and still parses whatever has already been logged.

## What the match does

`scar_auto_audit.scar` runs `Audit_RunAll()` as soon as the world exists.

Phase 1 records your faction, the squads and buildings you started with, and `World_GetHeightAt` on the 5 by 5 Langres grid at -140, -70, 0, 70, and 140. That grid is the meter-for-meter check against POZ2.

Phase 2 gives resources, reveals the fog, and spawns that faction's HQ, tier buildings, and the units the parity work keeps tripping over: British Bofors, 17-pounder, slit trench, Platoon and Company Command Posts, and weapon racks; Soviet Penals, Guards, M3A1, T-70M, and Katyusha; Wehrmacht Pioneers, Grenadiers, MG42, and PaK 40; US Forces Riflemen, ambulance, Stuart, and Sherman; OKW Volksgrenadiers, Sturmpioneers, and the sWS truck. Every spawn is one `POZ2_AUDIT_JSON:` line with the blueprint, model count, HP, weapons, and position.

Phase 3 runs four live probes. A Wehrmacht MG42 faces a rifle squad and the log records time to yellow suppression, time to red pinned, and how far the squad moves while suppressed. A smoke grenade and a mortar smoke round are ordered, and the log records how long the cloud lasts and how wide it is when the engine will list the entities. Commandos are spawned in the open and from an ambient house so the model counts (the 5-man section and the 3-man building spawn) are measured rather than assumed. Infantry and an M3A1 are moved onto a strategic point, including a load into the carrier, and the capture progress is logged.

`Audit_NextShot()` skips the current wait. `Audit_Reveal()`, `Audit_HideFow()`, and `Audit_ToggleFow()` are there if you want the fog changed by hand. `Audit_Look("british_tommies")` jumps the camera. `Audit_Reset()` stops the timer and despawns the scripted squads. Buildings stay until you restart the skirmish.

The camera poses are:

| File | What is on screen |
| --- | --- |
| `audit_01_start_state.png` | The match as it started, fog still as the game made it |
| `audit_02_height_origin.png` | World origin, the center of the height grid |
| `audit_03_lineup.png` | The faction's buildings and squads, fog revealed |
| `audit_04_suppression.png` | MG42 against the rifle squad |
| `audit_05_smoke.png` | The smoke order |
| `audit_06_commando.png` | Field commandos and the building spawn |
| `audit_07_capture.png` | Infantry and the M3A1 at a point |

## Where the numbers go

`parse_warnings_log.py` reads the log and writes:

`~/data-home/ai-data/poz2-captures/retail/retail_runtime.json`

Each record is kept, grouped by phase. Squad spawns are checked against `retail-truth-all-factions.json`: a spawned stem the truth file does not know is listed, and a multi-model squad whose live model count disagrees with that squad's popcap is listed. The commando pair is called out on its own, field section against the building spawn.

Height samples are compared only when you pass an POZ2 probe that uses the same `{x, z, y}` samples:

```bash
python3 <checkout>/tools/retail-runner/parse_warnings_log.py \
  --poz2 /path/to/poz2-heights.json
```

A sample is a mismatch when the two heights differ by more than one centimeter. The watcher also runs `tools/capture/compare_captures.py`, which rewrites `report.html` beside the capture folders from the 15-shot sheet. The audit PNGs sit in the retail folder next to that sheet.

Check the parser without a match:

```bash
python3 <checkout>/tools/retail-runner/parse_warnings_log.py --self-test
```

See the plan without touching the game:

```bash
<checkout>/tools/retail-runner/run_retail_audit.sh --dry-run --faction soviet
```

## Flags

```text
--dry-run           print the plan and exit
--faction NAME      soviet, german, aef, west_german, british, or all
--watch-log         follow warnings.log until the audit finishes
--launch           start Company of Heroes 2 with -dev
--from-start        replay shot markers already in the log
--log PATH          a warnings.log that is not in the usual Proton place
--root DIR          a capture root other than the default
--poz2 PATH     POZ2 height-probe JSON
```

The log search looks in the Steam libraries from `libraryfolders.vdf`, including `/mnt/games/SteamLibrary`, for app 231430. Screenshot tools, first one that works: `grim`, `spectacle`, `gnome-screenshot`, `scrot`, `import`.
