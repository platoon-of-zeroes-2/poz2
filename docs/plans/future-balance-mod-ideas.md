# Future Balance Patch & POZ2 Evolved Ideas

Ideas queued for an optional **POZ2 Balance / Evolved** ruleset or official community mod once core CoH2 retail parity is locked in.

**Guiding principle:** Keep **Classic CoH2 Parity** as the clean default mode (so retail replays, stats, and muscle memory always work 1:1), and ship balance/mechanic evolutions as a selectable lobby ruleset or built-in official mod.

---

## 1. Heavy-Crush Tanks Overrunning AT Guns

- **Concept:** Tanks with **Heavy Crush** (e.g., Tiger, King Tiger, IS-2, KV-2, Churchill / Crocodile, Pershing, Elefant, Jagdtiger) can physically run over and destroy deployed AT guns (and similar towed team weapons) at point-blank range, crushing the carriage instead of stopping or only grazing the crew.
- **Gameplay goal:** Rewards flanking and closing distance with heavy armor against unscreened AT guns, while making infantry screens, mines, and snares even more important for protecting an AT gun line.
- **Counterplay / tuning questions to test later:**
  - Require Heavy Crush (not Medium Crush) and a minimum forward speed so a snared/damaged-engine heavy tank cannot trivially overrun an AT gun.
  - Decide whether the gun is destroyed outright (`crush_weapon_carriage`) or decrewed + damaged to critical HP, and whether an abandoned AT gun can always be crushed by Medium+ tanks.

---

## 2. CoH3-Style Branching Battlegroups & Commander Rebalance

- **Concept:** Offer a redesigned **Battlegroup** system inspired by *Company of Heroes 3* alongside (or as a mode toggle over) classic CoH2 commanders:
  - Replace redundant/overlapping CoH2 commanders with a tighter roster of distinct **Battlegroups** per faction.
  - Each Battlegroup has **two specialization branches** with paired **either/or choices** at key CP tiers (letting players adapt mid-match instead of locking every ability before minute 0).
  - Rebalance underused doctrines, consolidate duplicate call-ins/passives, and tighten CP pacing so late-game abilities actually see play in standard 1v1–4v4 matches.
- **Technical fit:**
  - `poz2-sim` already runs data-driven commander abilities, CP unlocks, and `ModPack` overrides; extending it with a `BattlegroupTree` (branch nodes + mutually exclusive tier choices) and a matching Battlegroup drawer in `poz2-render` can reuse the existing doctrine/call-in pipeline cleanly.
  - Keep **Classic Commanders** intact for vanilla parity, replays, and ranked classic queues.

---

## 3. Future Backlog (Add More Here)

- *(Add additional balance / quality-of-life ruleset ideas as playtesting continues.)*
