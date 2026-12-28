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

- **Random Engine Crits Balance Discussion:** Non-snare random engine criticals from ordinary damage are disabled for now (only AT snares & mines damage engines). Revisit whether a predictable, skill-rewarding mechanic should replace random engine crits in the optional Evolved ruleset.
- **AT Gun Arc vs. Shot-Blockers:** Keep strict building shot-blocking for Classic CoH2 Parity; evaluate whether any partial-arc firing rules make sense for Evolved balance.
- **Contextual Unit-Grid Hotkeys:** Follow up with true retail CoH2 contextual grid hotkey mapping (`Q/W/E/R`, `A/S/D/F`, `Z/X/C/V` mapped cleanly per unit command slot rather than fixed global ability slots) alongside the existing WASD-camera preset.
- **War Speed Heavy Armor Doctrine Idea:** Optional commander unlock granting a timed War Speed mobility surge to heavy British armor (inspired by a playtest bug with a War Speed Churchill).
- **Queueable Quarter-Patch S-Mine Fields:** Allow placing smaller 15-munitions S-mine patches cleanly in a queue instead of only giant all-or-nothing fields.
- **Automatic HQ Anti-Air (Zero-Tedium AA):** Allow Schwerer Panzer HQ and similar dual-purpose emplacements to engage enemy recon/strike aircraft automatically without requiring a manual ground/air mode toggle.
- **Post-Retreat Auto-Heal & Rally Point:** Optional Advanced Match Rule letting players set a rally point (and optional auto-heal at base before marching back out) for retreating squads.
- **Handheld Weapon Salvage:** Quick salvage option on dropped PIATs, Bazookas, and Panzerschrecks.
- **Sturmpioneer MG-Only Bunkers:** Allow Sturmpioneers to build basic MG-only bunkers (no med/reinforce upgrades) like Volksgrenadiers/Pioneers.
- **Frozen Classic ("Phoenix Patch") vs. Live Evolved Ruleset:** Lock a pure 1:1 CoH2 parity ruleset ("Phoenix Patch" time capsule) for classic ranked play and replay/AI baselines, alongside a separate **Beta / Evolved** ruleset for experimental balance changes and community ideas.
- **Balance & Redesign Ideas for Evolved Ruleset:**
  - **USF Riflemen & Pathfinders:** Swap Riflemen Vet 2 (received accuracy) and Vet 3 (accuracy) bonuses so Riflemen trade and vet alongside Grenadiers earlier, or test 6-man / cheaper reinforce Riflemen to reduce Pathfinder dominance; alternatively test 0-weapon-slot Pathfinders or tuning Scott/Pack Howitzer alongside Riflemen buffs.
  - **Underused Doctrines & Units:** Give Wehrmacht Puma a real niche (e.g., lower CP / stronger timing), rebalance Assault Grenadiers (e.g., timed burst ability), audit AVRE / Sturmtiger / Paratrooper Tactical Assault cost & cooldown, and consider small munitions costs (5–10 muni) on mortar smoke shells.
  - **New Asymmetric Factions (Community / Post-1.0 Mod Packs):** Italy and **Imperial Japan** (fearless/under-provisioned identity: ambush tunnels instead of buildings, hidden booby-trapped/crawler ambushes, high-impact suicide AT/air abilities with permanent or steep economy trade-offs, tuned to match top-tier competitive armies).
  - **Realism Mod Mode:** Optional community mod/ruleset with realistic weapon ranges and munitions-costed indirect shells so mortars cannot fire infinitely for free.
  - **Replay Analytics Lens:** Structured post-match / multi-replay analytics queries ("track this metric across my replays") to evaluate balance experiments across human matches and mid-tier (human-reaction-speed) AI batches.
- **Original Standalone Music Pack (First Open-Asset Step):** Generate/compose an original WWII orchestral soundtrack (main menu, ambient tension, and combat stems — no Relic audio required) with a `Soundtrack: Original / Retail` selector in Options → Audio as the first modular step toward optional open assets.
