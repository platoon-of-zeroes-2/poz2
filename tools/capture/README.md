# Visual reference captures

A short, labeled pass over retail Company of Heroes 2 and POZ2. You set up each shot. The scripts only take the screenshot and file it. They do not launch either game, click the window, or drive a match overnight.

Pictures stay out of git:

`~/data-home/ai-data/poz2-captures/retail/`
`~/data-home/ai-data/poz2-captures/poz2/`

The comparison sheet is `report.html` in that same folder.

## The 15 shots

| File | What has to be on screen |
| --- | --- |
| `01_lobby.png` | Custom-match lobby, Langreskaya, Soviet vs Wehrmacht, loadout chips readable |
| `02_commander_bulletin.png` | Commander and bulletin picker open, names not cut off |
| `03_soviet_hud.png` | Soviet HQ selected: command card, resources, minimap, full bottom bar |
| `04_wehrmacht_hud.png` | Same frame, played as Wehrmacht |
| `05_usf_hud.png` | Same frame, played as US Forces |
| `06_okw_hud.png` | Same frame, played as OKW |
| `07_british_hud.png` | Same frame, played as British |
| `08_engineer_build.png` | Combat Engineers, build menu on the base-building page |
| `09_penal_upgrade.png` | Penals only. Left-of-grid slot is the PTRS upgrade, not reinforce |
| `10_guards_upgrade.png` | Guards only. Left slot is the DP-28. Model is Guards, not Conscripts |
| `11_t70_card.png` | T-70M card and the light-tank mesh, not a T-34 |
| `12_m3a1_card.png` | M3A1 card, scout-car mesh, guns visible |
| `13_katyusha_card.png` | Katyusha card, rocket rack, barrage button |
| `14_langres_houses.png` | Cottage row, walls and roofs readable, fog not covering them |
| `15_fog_foliage.png` | Fog edge, trees or bushes, and a house. Take this before revealing the map |

`shots_manifest.json` is the list the scripts use: id, filename, description, features to check, camera, and selection.

## Retail, about five minutes

Set the game to 3840x2160 (borderless or fullscreen) before you start. Put a terminal on another monitor, or use `--countdown` so you can leave the game focused.

1. Steam launch option: `-dev`. That opens the SCAR console. CheatCommands Mod II is optional; its Ctrl+F1 fog key is only the fallback.
2. Custom skirmish, Langreskaya, you as Soviet, Wehrmacht Easy. Do not start yet.
3. In a terminal:

```bash
<checkout>/tools/capture/capture_retail.sh --countdown 4
```

4. Shot 01 is the lobby. Shot 02 is the commander and bulletin picker. Enter captures early, `s` skips, `q` quits.
5. Start the match. Open the console with Ctrl+Shift+~ or Alt+Shift+~ and paste:

```
dofile("Z:/<checkout>/tools/capture/scar_showcase.scar")
```

Proton maps the Linux disk as `Z:`. The file calls `Showcase_Setup()` on its own. You get resources, population, and a lineup beside each start: Soviet HQ through T4, Engineers, Conscripts, Penals, Guards, Sniper, M3A1, M5, T-70M, T-34/76, Katyusha, and the Wehrmacht HQ through T4 plus an MG42. Fog stays as the match made it.

6. The next prompt is `15_fog_foliage.png`. Frame the fog edge with trees and a house, then let the shutter fire. After that, in the console:

```
Showcase_Reveal()
```

7. Continue the prompts. `Showcase_Look("penals")` (and `engineers`, `guards`, `t70`, `m3a1`, `katyusha`, `mg42`, `hq`) jumps the camera. Click that one squad. For engineers, open the build menu on the base page. POZ2 uses V for that page and B for the other; retail uses the command card.
8. `14_langres_houses.png` is a cottage row with nothing selected (Escape).
9. Shots 04 through 07 are separate skirmishes, one faction each. Press `s` on those prompts and come back with `--only 04` (or `05`, `06`, `07`) after you start that faction. `q` after the Soviet pass leaves the files you already saved.

A second dofile will not stack another row. `Showcase_Reset()` then `Showcase_Setup()` rebuilds the squads. Buildings stay until you restart the skirmish.

`Showcase_SpawnExtras()` also drops USF, OKW, and British rows on player 1. Their command cards are only a fair HUD shot when you are playing that faction.

To hang the same setup off a win-condition script, paste the `dofile` line at the bottom of a copy of the normal victory condition. Do not replace the victory condition with this file.

## POZ2

The client opens at 1440x900. Resize it to the 4K monitor before the first shot.

```bash
./target/release/poz2-client --menu
./target/release/poz2-client --map langres.sgb --team0-faction soviet --team1-faction german
```

Faction codes for the other HUD shots: `german`, `aef`, `west_german`, `british`.

```bash
<checkout>/tools/capture/capture_poz2.sh --countdown 4
```

F1 selects the HQ, V opens the engineer build menu, F7 cycles fog (Team 0, not Observer, for the fog shot), F10 closes the menu, Escape clears the selection. There is no SCAR console on this side. Select the same units the retail sheet names. Existing PNGs are skipped unless you pass `--overwrite`.

## The sheet

```bash
python3 <checkout>/tools/capture/compare_captures.py
```

Open `~/data-home/ai-data/poz2-captures/report.html`. Each row is retail on the left and POZ2 on the right, plus the missing-shot list. Dimensions are read from the file. A size that is not 3840x2160 is marked, and the two sides are flagged when they disagree. `--dry-run` prints that checklist and does not write the file.

Each capture also updates `metadata.json` in that side's folder with width, height, timestamp, and which tool took the shot.

## Flags

```text
--list                  shooting order
--overwrite             replace a PNG that is already there
--countdown 4           shutter after four seconds
--hotkey space          one key in the terminal captures
--only 09,11            ids or filenames
--start-at 08           resume
--fullscreen            whole screen, ignore the window match
--title "Company of Heroes"
--root DIR              somewhere other than the default capture root
--manifest PATH
```

Screenshot tools, first one that works: `grim`, `spectacle`, `gnome-screenshot`, `scrot`, `import`. On Hyprland, `hyprctl` supplies the window rectangle and `grim` can grab it without raising the game. On X11, `xdotool` does the same for `import`. On KDE Wayland, use `--countdown` with the game focused; `spectacle` then takes the full screen.

## Files

| File | Role |
| --- | --- |
| `shots_manifest.json` | The 15 shots |
| `scar_showcase.scar` | In-match lineup, resources, fog reveal |
| `capture_retail.sh` | Retail screenshots |
| `capture_poz2.sh` | POZ2 screenshots |
| `capture_lib.sh` | Shared walk, sourced by the two scripts |
| `compare_captures.py` | HTML sheet |
