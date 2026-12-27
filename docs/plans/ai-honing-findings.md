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
  2. Add proactive **Soviet mortar flare** usage (`82mm` / `120mm` Vet 1 flare) into fogged choke points and contested VPs before pushing.
  3. Wire **recon call-in planes**, **Wehrmacht Pioneers** (extended sight), and **cheap screening/probe squads** (Conscripts, Pioneers, Rear Echelons, Sturmpioneers) to lead advances before committing HMGs or armor.
  4. Catch AI up with `v0.94`–`v0.95` mechanics: OKW Forward Retreat toggle (`PT-09`), hard-blocking barbed wire cutting (`BUG-685`), dynamic crater cover (`v0.95.0`), and `BUG-719` (`second-barrage` frequency + Soviet Defensive Tactics Anti-Tank Overwatch munitions reservation).

---

## 2. How to Resume Later

```bash
git checkout -b ai-honing wip/ai-honing
git rebase main
```

Remove the temporary `HONE` env-var tuning helper in `ai_gun_screen.rs` once parameters are finalized, verify full A/B rubric gains + 5-map `--full` soak + determinism/replay parity, and merge.
