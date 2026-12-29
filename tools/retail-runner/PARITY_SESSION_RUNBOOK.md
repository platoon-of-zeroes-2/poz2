# Parity session, step by step

This is one sitting with the retail game, about 41 minutes at normal speed plus loading. You start a skirmish, paste one line and watch. The script spawns its own units, measures six things and writes the numbers to the game's log.

**Offline skirmish only.** Never use `-dev` or the console in automatch or any online game, and take the launch option off again afterwards.

## Before you start

1. In Steam, open the properties of Company of Heroes 2 and set the launch option to `-dev`.
2. Get the line to paste. In a terminal:

   ```bash
   python3 <checkout>/tools/retail-runner/parse_parity_probes.py --console-line
   ```

   It prints this line with your real folder in place of `<checkout>`:

   ```
   dofile("Z:/<checkout>/tools/retail-runner/scar_parity_probes.scar")
   ```

   `Z:` is how the game sees the Linux disk. Copy the line.

## Set up the match

3. Start the game and create a custom skirmish:

   | Setting | Choose | Why |
   | --- | --- | --- |
   | Map | Semoskiy | It has the largest open, flat patch far from every base. If it gives trouble, use the four-player Fields of Winnekendonk, whose patch is a little smaller |
   | You | Wehrmacht | The bunker test needs a Wehrmacht owner |
   | Opponent | One Easy Soviet AI, on the enemy team | The script switches it off and uses it as the owner of the targets |
   | Victory | Annihilation, if offered | Victory points cannot end the match halfway |
   | Speed | Normal | Another speed would distort the timing |

   Avoid winter maps. Snow and cold change how squads behave. Avoid small or crowded maps too, such as Road to Kharkov. The tank test needs about 30 m of open ground in every direction and cannot give a fair answer without it.

4. Wait until the match has started and you can see your base. Leave your units alone from here on.

## Run it

5. Open the console with Ctrl+Shift+~ or Alt+Shift+~, paste the line and press Enter. All six probes start by themselves.
6. Close the console and watch. Do not pause, change the speed or give orders, with one exception in the barrage test below. The camera jumps to each test.

What you will see, in order:

| Probe | About | On screen |
| --- | --- | --- |
| Setup | 1 min | Two rifle squads appear and vanish while it looks for open ground |
| `suppression` | 14 min | A machine gun fires at a rifle squad, in the open, behind a fence and behind sandbags. The gun vanishes and the squad recovers |
| `point_blank` | 11 min | A rifle squad shoots at another from close by. The target stands in the open, behind sandbags or in a house |
| `target_priority` | 8 min | A tank first meets an enemy tank alone. Then it fires at infantry and an enemy tank appears in front of it or beside it. The enemy tank shoots back |
| `capture` | 4 min | Four different squads take the same point, one after another |
| `bunker_upgrades` | 1 to 2 min | Five bunkers near your base, each getting two upgrades, and one bunker on the test ground |
| `barrage` | 4 min | Walking Stuka, Katyusha and mortar fire at a group of squads |

**The one time you may have to act.** In the barrage test the script orders the guns itself. If the game refuses that, the camera moves to the gun, nothing fires, and the console shows a line that starts with `YOUR TURN`. Select that gun and order its normal barrage on the group of squads in front of it, as you would in a match. For the Walking Stuka, drag the line of fire straight away from the gun. You have 45 seconds. If you miss it, the case is logged as invalid and the run goes on.

The targets do not die. That is on purpose. Units also vanish between tests, which is the script cleaning up.

The run is over when the console shows `POZ2_PARITY_DONE`. The full run may take a few minutes more or less than this estimate, and `Parity_Status()` shows how much is left.

## Commands while it runs

Type these in the console:

| Command | What it does |
| --- | --- |
| `Parity_Status()` | Where it is and how long is left |
| `Parity_Skip()` | Ends the current case and goes on |
| `Parity_Skip("probe")` | Ends the rest of the current probe and goes on |
| `Parity_Reset()` | Stops and removes everything the script spawned |
| `Parity_Run("suppression")` | Runs one probe again. Use any name from the table above |
| `Parity_RunAll()` | Starts all six again |
| `Parity_Help()` | Lists these commands |

Starting a run stops the one that is going. If you have to stop early, what has been measured so far is still in the log.

## Save the results

7. **Do this before you start the game again.** The game empties its log every time it starts. In a terminal:

   ```bash
   python3 <checkout>/tools/retail-runner/parse_parity_probes.py
   ```

   It finds the log and prints one line per probe. The report is `parity_probes.md` in `~/data-home/ai-data/poz2-parity/retail-probes/`, with the same data in `parity_probes.json` and a copy of the log lines in `raw/`. Set `POZ2_PARITY_DIR` to use another folder. The tool refuses to write inside the repo, because retail numbers stay private.

8. If a probe shows many cases that are not `ok` and the match is still open, run that probe again with `Parity_Run("name")`, then repeat step 7. The report adds the usable cases of all runs in the log together, so a rerun adds to the first try and takes nothing away.

`--list` shows the runs in the log, `--run ID` reports on one of them, and `--log PATH` reads another file. Use `--run ID` if something went wrong in one run, for example because you gave the units orders, and you do not want it in the numbers.

## If something looks wrong

- **A line of red text.** Keep going if units still appear and vanish. The script catches failed calls, logs them and moves on, and the report lists them at the end. Note roughly when it appeared.
- **Red text and nothing moves for two minutes.** Type `Parity_Status()`. If the case does not change, type `Parity_Skip()`. If that does nothing, type `Parity_Reset()` and paste the line again.
- **Red text as soon as you paste the line.** The path is probably wrong. Copy the line from step 2 again.
- **"No match is running yet".** Paste the line again once you can see your base.
- **No open ground found.** Start a new skirmish on the other map in the table.
- **The console says the test ground is "poor".** The patch is small. The run still works, but do not trust its `target_priority` answers. The report repeats this at the top.
- **The parser says there are no parity lines.** The game was started again after the run, or the run never began.

## What each probe answers for POZ2

| Probe | Question |
| --- | --- |
| `suppression` | How long each machine gun needs to suppress and pin a squad, how much light and heavy cover slow that, and how long recovery takes |
| `point_blank` | Whether heavy cover and houses stop protecting at close range, and between which distances that changes |
| `target_priority` | Whether a tank drops infantry for an enemy tank, with its main gun or with all weapons, how soon, whether the side matters, and which of its weapons fire |
| `capture` | Whether British squads and the officer capture at a different rate from a standard squad |
| `bunker_upgrades` | Which second upgrade the game allows after the first, ordered the way a player orders it |
| `barrage` | The time between shells of each barrage |

## How to read the report

- `ok` is a usable measurement. `invalid` means the setup did not hold, for example the squad did not get its cover, so no result is claimed. `timeout`, `error`, `skipped`, `truncated` and `missing` are not results either.
- "Not measured" is never a zero. "Not reached" means the squad was never suppressed or pinned within the time limit. "Over" and "at least" mean that some repeats never got there, so the real value is higher.
- Shooting is random. Point blank has four repeats per case, so trust a large difference and treat a small one as a hint. Run the probe again for more, and the report counts all repeats together.
- In `point_blank`, check the three distance columns. No pair of soldiers in a 9 m case is 10 m or more apart, and none in an 11 m case is 10 m or less apart, else the case is invalid. When the squads spread too far, the script moves that case, and the later ones at the same distance, half a metre further from the limit, and the columns show it. A house case is compared with open ground at the distance measured for that house (`garrison_control`), not with the open case of the same name.
- In `target_priority`, "held" means every weapon stayed on the infantry, "switched" means all of them went to the tank, and "split" means some did each. The `main_gun` rows have the machine guns switched off, so they speak for the main gun alone. The `control` rows check that the tank does engage an enemy tank on that side at all. Without that, the other rows of the side are invalid.
- The game has no documented call that names the weapon that fired. Main gun, coaxial and hull gun are inferred by switching the others off. A weapon that was seen silent only once is "inconclusive". The coaxial gun sits on the main gun's mount, so a second case leaves the main gun on without damage, and "no" is claimed only when both cases stay silent.
- For the bunkers, look at the last column. It is "yes" only when a bunker outside supply was refused its upgrade, which shows that the orders keep to the game's requirements.
- The barrage rows name how the shells were detected and which order worked. Health drops on the targets are the weakest method. When the Walking Stuka's row says "no" under "Direction given", the script's order had no direction to give. The times between shells are still good, but the number of shells may be too low and the hits on the targets mean nothing.
