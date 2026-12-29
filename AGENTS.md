# Agent guide

Read this first if you are a coding agent working on Platoon of Zeroes 2 (POZ2).
[CONTRIBUTING.md](CONTRIBUTING.md) has the setup, the crate map and the pull request steps.

## What this is

POZ2 is an open-source engine, written in Rust, that plays *Company of Heroes 2* multiplayer from
the player's own copy of the game. The goal is parity: units, numbers, text and timing match the
retail game unless a difference was decided on purpose.

- `crates/poz2-sim`: the battle simulation. No Bevy, no clock, no file access while a match runs.
- `crates/poz2-map`: maps, props, cover, navigation and the portable maths.
- `crates/poz2-render`: the client. It shows what the simulation says and decides nothing.
- `crates/poz2-vfs`, `poz2-chunky`, `poz2-rgd`: readers for the game's archives.
- `tools/parity-engine`: compares POZ2 with the game's data. `tools/retail-runner`: measures the
  retail game itself.

This repository is public. Never commit game files, values or text dumped from the game, reports
from the parity tools, personal names or private paths. Run `scripts/public-hygiene-check.sh`
before you hand work over.

## Same result on every machine

Multiplayer is lockstep between Linux and Windows. One differing bit ends the match.

- In `poz2-sim` and `poz2-map` use `poz2_map::portable_math` for `sin`, `cos`, `atan2`, `hypot`,
  `exp`, `ln`, `powf` and the rest. The `std` versions differ between systems; `clippy.toml`
  refuses them.
- Never let `HashMap` or `HashSet` order reach the simulation. Use `BTreeMap`, `BTreeSet`, or sort.
- Randomness comes from the match's seeded generator only. No system clock, thread order, pointer
  values or environment.
- Players and AI act only through `SimCommand`. The client never writes simulation state.
- Values read from the game's files must be the same for every player in a match.

## Data-Driven First

Most parity bugs came from typing in what the game's data already says. These ten rules apply to
every change in `poz2-sim`, `poz2-map` and `poz2-render`.

1. **Search before you write.** Run `tools/parity-engine/parity_audit.py field-search <term>`
   before adding a rule or a number. Name the retail path you found in the code and the commit
   message, or write "no retail field" with the terms you searched.
2. **A retail number is never typed.** Read it live, or keep it in a generated table whose header
   names the command that regenerates it and which a `live_` test checks. `// Retail: 35.0` above
   a literal is a defect.
3. **Key by retail stem**, never by role, army, display name or part of a name. `SquadRole` is for
   behaviour that truly belongs to a whole class, never for a stat, cost, text or sound.
4. **Keep retail's shape.** Requirements stay trees, actions stay lists, hardpoints stay lists with
   their parent and origin, grid cells stay `(row, col)`, and targeting keeps the retail target type
   and direction requirement. Use an enum only for a closed set that the engine itself defines.
5. **One loader, two outputs.** The built-in offline stats are a snapshot written by the loader that
   reads the live game. There is no second copy kept by hand.
6. **Events carry identity.** An event names the squad, the entity or hardpoint, the weapon stem and
   the cause. The client never guesses them from a position.
7. **Text players see comes from the game's string file**, by string id. POZ2's own interface text
   is the exception.
8. **The ledger only moves forward.** A change that stops reading a field changes that field's line
   in `parity/field-ledger.toml` and says why. `parity_audit.py ledger --write` adds new fields; the
   ones no rule covers arrive as `undecided`. A line settled by hand carries `by = "hand"` and a
   reason, and the tool leaves it alone.
9. **Every parity fix leaves a detector**: a rule in `parity/rules/`, a `live_` test or a retail
   probe that would have caught the bug.
10. **A deliberate difference is written down** as a ledger entry with the maintainer's decision and
    its date. Without one it is a bug.

`scripts/data-driven-lint.sh` points out added lines that look like they break rules 2, 3 or 7. A
line that is right as it is takes `// data-driven-ok: <reason>`.

## Parity checks advise, they do not block

Until 1.0 the parity engine, the ledger check and the lint only report (issue #58). They never fail
CI or hold up a merge, and nobody should wire them in as a required check. Hygiene, clippy, tests
and the cross-system determinism check still block, as before.

A finding is a difference in data, not proof of a bug. Check the code path, and use a retail probe
where the meaning of a field is unclear, before you change behaviour.

## Unattended parity work

- Work on the branch `parity/trip` or a branch from it, and open **draft** pull requests onto
  `parity/trip`. If the branch does not exist yet, create it from `main`. Never merge to `main`, and
  never turn on auto-merge.
- CI only runs for pull requests onto `main`, so nothing checks a pull request onto `parity/trip`
  for you. Run everything under "Before you hand over" yourself and put the results in it.
- Fix root causes marked **S** (safe) and **M** (fix, add a behaviour test, flag it for review).
- Only report root causes marked **H**: suppression, target choice, critical tables, anything whose
  meaning is unclear, and deliberate differences. A person decides those.
- One root cause per pull request. Name the finding ids and the retail paths, never the values.

## Looking at captures

For automated visual parity checks (Layer 2), agents may inspect frames rendered by POZ2 itself
inside the local capture output directory (`POZ2_CAPTURE_DIR`, outside the repository).

This covers POZ2-rendered capture frames only, not arbitrary images on the machine. If the host
environment enforces an approval gate before opening images, respect that gate and never work
around it.

## Before you hand over

```bash
scripts/public-hygiene-check.sh
scripts/data-driven-lint.sh --base <target branch>
tools/parity-engine/parity_audit.py run        # needs an installed copy of the game
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p poz2-sim -p poz2-map
cargo run --release -p poz2-cli -- soak-test --full --verify-determinism --verify-replay
```

Reports go to `POZ2_PARITY_DIR` (outside the repository). The tools refuse a folder inside the
repository, because the reports hold retail values.
