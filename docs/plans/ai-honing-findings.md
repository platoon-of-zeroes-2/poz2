# AI Honing Findings & Resume Plan

Diagnostic findings captured from the initial `v0.95.1` AI honing investigation (paused so player-facing HUD, UX, and options work can ship first). Full working-in-progress probe, A/B bench, and initial rules are saved on local branch `wip/ai-honing` (`2b5f752`).

---

## 1. Root Causes Proved by Headless Benchmarks

Built a read-only `DisciplineProbe` (`match_play/field_discipline.rs`) and fast A/B harness (`examples/ai_discipline.rs`, ~24 full matches in 11 s) measuring base crowding, unscreened HMGs, HMG retreats, flare/recon usage, and which unit class spots enemy MGs/AT guns first.

### A. Why AI Infantry Blobs in Base
- **Finding:** Healthy, full-strength squads idle in base `<2%` of the time from AI level 5 upward. The squads visibly clumped in base are **understrength squads waiting indefinitely to reinforce or heal when manpower is low**.
- **Mechanism:** The existing reinforcement loop distributed individual replacement models across waiting squads without prioritizing completion, so when the AI was low on manpower none of its 5–7 hurt squads ever reached full strength—they all stood bunched in the base yard for minutes while the enemy walked onto every point.
- **Drafted fix (`ai_base_turnover.rs` on `wip/ai-honing`):**
  - `Rule::RefillInTurn`: concentrate manpower on the squad missing the fewest models first so squads finish reinforcing and deploy out one by one instead of starving each other.
  - `Rule::GoShort`: if an understrength squad receives no refill/heal for 10 s (at `>=60%` HP) or 30 s (at `>=45%` HP), send it back into the field short-handed rather than stalling in base indefinitely.

### B. Why AI HMGs Push Unprotected & Repeatedly Retreat
- **Finding:** HMGs lacked an infantry screen **40–55% of the time** on contested ground and retreated **4–5 times per match**.
- **Root cause:** The objective-guard allocator counted an HMG stationed on a point as *"this point is already guarded"*, which actively drove friendly infantry **away** to other points and left the HMG stranded alone!
- **Drafted fix (`ai_gun_screen.rs` on `wip/ai-honing`):**
  - `Rule::GunScreen` + `Rule::GunRecall`: keep HMGs behind friendly screening squads and recall isolated HMGs when enemies approach. Initial A/B runs **halved HMG retreats**, and the next tuning step is making HMGs follow/join infantry-held objectives instead of repelling infantry from HMG objectives (so win-rate / rubric strength goes up alongside lower HMG retreats).

### C. Vision & Recon Gaps
- **Finding:** Baseline AI fires **0 Soviet mortar flares per match**.
- **Remaining work when resumed:**
  1. Finish tuning `ai_gun_screen.rs` objective sharing so HMG screening improves both survival and match strength.
  2. Add proactive **Soviet mortar flare** usage (`PM-41 82mm` Vet 1 flare; `HM-38 120mm` Vet 1 is Delayed Fuse) into fogged choke points and contested VPs before pushing.
  3. Wire **recon call-in planes**, **Wehrmacht Pioneers** (extended sight), and **cheap screening/probe squads** (Conscripts, Pioneers, Rear Echelons, Sturmpioneers) to lead advances before committing HMGs or armor.
  4. Catch AI up with `v0.94`–`v0.95` mechanics: OKW Forward Retreat toggle (`PT-09`), hard-blocking barbed wire cutting (`BUG-685`), dynamic crater cover (`v0.95.0`), and `BUG-719` (`second-barrage` frequency + Soviet Defensive Tactics Anti-Tank Overwatch munitions reservation).

---

## 2. High-ELO Tactical Combos to Teach Elite / Grandmaster AI

- **Crater-Camo Ambush & Steal Combo (Commandos, Stormtroopers, Jäger Light Infantry, Partisans, Fallschirmjäger):**
  1. Exploit fresh yellow/green shell craters (including craters dug by own Land Mattress / mortar / artillery barrages) and cover lines to stay **camouflaged in Hold Fire** while infiltrating behind or beside an enemy team weapon (e.g. MG42, PaK 40, mortar).
  2. Hold fire until inside grenade/ambush range → **throw Gammon Bomb / Bundle Grenade** → immediately break Hold Fire to open up at point-blank with ambush DPS bonus.
  3. If the weapon decrews and the area is safe, **immediately steal / recrew** it with an eligible squad.
  4. When vetted and forced to disengage or retreat, **pop smoke grenade** on the retreat path to break line-of-sight and escape alive.
- **Packaged Neural / Decision Model Direction (Future):**
  - Keep fast micro/execution in deterministic Rust (`poz2-sim`), and explore a compact pure-Rust **< 2 MB Strategic & Sector Decision Model** trained via imitation learning from CoH2 `.rec` + POZ2 `.oc2rec` replays plus parallel headless self-play on workstation hardware — zero GPU required on player machines, `< 0.3 ms` CPU inference, 100% bit-identical in multiplayer lockstep.
- **Playtest Round 2 AI Observations (2026-12-27):**
  - **Fair Indirect-Fire Reaction Scaling:** Grandmaster (Lv 18–20) may still react to mortar launch sound cues, but **lower/mid AI levels** should not dodge barrages until shells hit or projectiles enter vision — otherwise indirect fire feels useless below Grandmaster.
  - **Late-Game Unit Diversity & Anti-Blob Artillery:** Ensure OKW mixes in Obersoldaten, Stuka zu Fuss, and Jagdpanzer IV (not just Panzer IV spam), bring light vehicles out slightly earlier when appropriate, and build rocket artillery (Panzerwerfer / Stuka / Katyusha) to punish support-weapon blobs.
  - **Flank Awareness & Ally Ping Response:** Avoid tunnel-visioning the center VP while leaving flanks uncontested for minutes; react to named ally pings (`Attack` / `Defend`) with a committed wave.
  - **Economy & Support-Weapon Micro:** Pick up nearby dropped weapons more reliably, keep captured non-AT team weapons at a skeleton crew (2–3 models) until vetted to save pop cap, buy Soviet 7-man Conscript upgrades and merge into expensive squads (Penals/Guards/Shocks) to save manpower late-game.
  - **Predictive Grenade/Molotov Throws:** Lead moving squads by throwing grenades/Molotovs onto the cover they are moving into rather than the empty ground they just left.
  - **Vehicle Spacing & Smarter Retreats:** Avoid friendly tanks blocking each other in smoke, and prefer retreat paths through friendly lines rather than running straight through enemy positions when two routes are close in distance.
  - **No Wind-Up Cheating on Stuka/Indirect & Build AT Guns:** Never let AI dodge Walking Stuka or indirect barrages during aim/wind-up before rockets actually fire and become audible/visible; also ensure AI builds AT guns reliably against medium/heavy armor instead of over-relying on skill-smoke/vehicles alone.
  - **Replay Training Corpus:** Tonight's real human 1v1 and 2v2 `.pz2rec` replays are available for imitation/tactics study alongside historical CoH2 `.rec` replays.

---

## 3. How to Resume Later

```bash
git checkout -b ai-honing wip/ai-honing
git rebase main
```

Remove the temporary `HONE` env-var tuning helper in `ai_gun_screen.rs` once parameters are finalized, verify full A/B rubric gains + 5-map `--full` soak + determinism/replay parity, and merge.
