# Overnight AI Honing & Packaged Decision Model Plan

## Goal

Upgrade POZ2's Tactical AI (`crates/poz2-sim/src/ai*`) in three measurable stages—first landing proven rule fixes, then prototyping a compact, 100% deterministic pure-Rust **Strategic & Tactical Decision Model (`< 2 MB` weights, `< 0.3 ms` CPU inference, zero GPU needed on player PCs)** trained on the workstation's i7-13700K + RTX 5080.

---

## Stage 1 — Land Proven Rule Fixes & High-ELO Combos (Immediate Win)

Resume from local branch `wip/ai-honing` (`2b5f752`) rebased on `main` (see [ai-honing-findings.md](ai-honing-findings.md)):

1. **Base Reinforcement Turnover (`ai_base_turnover.rs`):**
   - Prioritize completing the squad missing the fewest models first (`RefillInTurn`) instead of starving 5–7 hurt squads in base.
   - Re-deploy understrength squads (`GoShort`) if no refill/heal arrives within 10 s (`>=60%` HP) or 30 s (`>=45%` HP).
2. **Infantry-Screened HMG Advances (`ai_gun_screen.rs`):**
   - Stop counting a stationed HMG as "point already guarded" so friendly infantry stop abandoning HMG objectives.
   - Keep HMGs positioned behind screening infantry and recall isolated HMGs when enemy squads close in.
3. **Proactive Vision & Recon:**
   - Fire **Soviet PM-41 82mm Vet 1 Mortar Flares** (note: HM-38 120mm Vet 1 is Delayed Fuse, not Flares) into fogged choke points and contested VPs before pushes.
   - Use **recon call-in planes**, **Wehrmacht Pioneers** (extended sight), and cheap probe squads ahead of HMGs and armor.
4. **High-ELO Tactical Combos & v0.94–v0.95 Catch-Up:**
   - **Crater-Camo Ambush & Steal (Elite/Grandmaster):** Camouflaged squads (Commandos, Stormtroopers, Jäger Light Infantry, Partisans, Fallschirmjäger) exploit fresh craters/cover in Hold Fire → close to grenade range → throw Gammon/Bundle grenade → drop Hold Fire for ambush burst → recrew decrewed enemy MGs/AT guns → pop vet smoke on retreat.
   - Catch AI up with OKW Forward Retreat (`PT-09`), barbed-wire cutting (`BUG-685`), dynamic crater cover (`v0.95.0`), and `BUG-719` (`second-barrage` + Soviet AT Overwatch munitions reservation).
5. **Verification Gate:** Measure before/after with `examples/ai_discipline.rs` + full 5-map `--full --verify-determinism --verify-replay` soak. Only keep changes that **improve** both discipline metrics (base idle %, unscreened HMG %, HMG retreats, flares fired) AND match win-rate / VP control.

---

## Stage 2 — Replay Imitation Dataset & Tiny Strategic Brain Prototype

1. **Dataset Extractor (`poz2-cli` or standalone experiment script outside tracked binaries):**
   - Parse available retail CoH2 `.rec` and POZ2 `.oc2rec` replays through `poz2-replay` + `poz2-sim`.
   - Sample every 5–10 s of match time: compact ~150-float feature vector (MP/Muni/Fuel + income, VP/Fuel/Muni sector ratio, own army class counts, spotted enemy class counts, tech tier, match clock) → next build/tech/upgrade/call-in category.
2. **Train Compact Model on RTX 5080 (Python/PyTorch in scratch/experiment dir — keep heavy checkpoints out of git!):**
   - Small 2-layer MLP (`150 → 128 → 64 → N_actions`, ~25k–50k params = **< 200 KB** in `f16`/`i16`) or compact GBDT ensemble.
   - Export quantized `i16` / deterministic fixed-order `f32` weights + pure-Rust zero-dependency inference module in `crates/poz2-sim/src/ai/`.

---

## Stage 3 — Parallel Headless Self-Play Fine-Tuning (Workstation Overnight)

1. **Headless Tournament Harness (13700K CPU, `bin/hub-heavy run --`):**
   - Run parallel headless `poz2-sim` matches (4–8 workers, memory-safe, zero GPU contention) pitting candidate policy weights against current Grandmaster AI across all 5 factions and 1v1/2v2/4v4 maps.
   - Multi-objective fitness: win rate, VP margin, army preservation (low wipes / low HMG retreats), map spread (anti-blobbing), and anti-armor reaction time.
2. **Evolutionary / CMA-ES / PPO Update Loop:**
   - Evolve or fine-tune the Strategic + Sector-Allocation weights over generations overnight; log Elo progression and discipline metrics per generation into `docs/log/`.
3. **Determinism & Size Guarantee Before Shipping:**
   - Pure-Rust inference with fixed summation order (or integer `i32` accumulation) — **bit-identical** on Linux x86_64 and Windows x86_64 (`--verify-determinism --verify-replay` 5/5 PASS).
   - Packaged weights strictly **`< 2 MB`** total, `< 0.3 ms` per decision, zero external runtime files or GPU required on player machines.

---

**Status (2026-12-31):** done as `poz2 ai-evolve`: integer weights evolved by self-play one against one and two against two, shipped in `ai_decision_weights.rs` and on from level 10 (see [ai-honing-findings.md](ai-honing-findings.md), section 3). Four against four needs weights of its own.

---

## Safety & Hygiene Rules for Overnight Run

- Check `free -h`, `nvidia-smi`, and `journalctl -k -b | grep -iE "Oops|rcu.*stall"` before starting any heavy GPU/CPU phase.
- Never run PyTorch GPU training concurrently with heavy `cargo` builds/tests.
- Keep all datasets, PyTorch checkpoints, and raw tournament logs outside git (under `~/data-home/ai-data/poz2-ai/` or scratch); only clean Rust code, compact verified weights (if Stage 2/3 passes full soak + A/B gates), and a dated summary report in `docs/log/` enter the repo.
- Do **not** auto-push to GitHub or deploy to `poz2.org` overnight — commit cleanly on a feature branch (e.g. `ai-honing-and-decision-model`) and leave a crisp morning report with benchmark tables for JD to review!
