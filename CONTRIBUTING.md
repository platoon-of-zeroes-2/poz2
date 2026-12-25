# Contributing to Platoon of Zeroes 2

Thanks for your interest in contributing to **Platoon of Zeroes 2 (POZ2)**!

## License

POZ2 is licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — see [LICENSE](LICENSE). All contributions are submitted under the same license.

## Clean-Room & Asset Policy

- **Never commit copyrighted game files** (`.sga`, `.rgd`, `.sgb`, `.ucs`, textures, audio, models, or binaries from *Company of Heroes 2*).
- Run `./scripts/public-hygiene-check.sh` before opening a PR to verify no proprietary assets or local machine paths slipped in.

## Workspace Layout

POZ2 is a Rust workspace (`Cargo.toml`) split into focused crates:

| Crate | Responsibility |
| --- | --- |
| `poz2-vfs` | `.sga` archive reader and virtual filesystem |
| `poz2-chunky` | Relic Chunky binary container parser |
| `poz2-rgd` | `.rgd` attribute / game-data parser |
| `poz2-art` | Models, textures, animations, and material loaders |
| `poz2-map` | `.sgb` / `.sga` map loading, terrain, cover, and pathing grids |
| `poz2-sim` | Pure-Rust deterministic 8 Hz simulation and AI (zero Bevy dependency) |
| `poz2-replay` | Deterministic replay recording, scrubbing, and playback |
| `poz2-net` | Lockstep networking, P2P (`iroh`), and dedicated server (`poz2-server`) |
| `poz2-render` | Bevy 0.15 / wgpu client, HUD, audio, VFX, and input (`poz2-client`) |
| `poz2-cli` | Headless CLI tools (`soak-test`, `info`, `maps`, `stats`, release signing) |
| `poz2-web` | Optional self-hosted update & telemetry server |
| `poz2-version` | Compile-time version and commit metadata |

## Code Organization Convention

- **Organize by domain, not by milestone.** The cleanup of milestone-named files (`m21.rs`, `m70_*.rs`, `ai_m85.rs`, etc.) from early rapid iteration is complete: no such file remains under `crates/`. `poz2-sim` is split into domain folders (`combat`, `garrison`, `cover`, `vehicles`, `indirect`, `base`, `abilities`, `construction`, `commanders`, `movement`, `squads`, `visibility`, `match_play`, `snapshot`) and `ai_*` modules.
- **Do not add new `m<N>*` milestone-named source or test files.** Place new logic and tests in the appropriate domain module.

## Running Checks Locally

```bash
# Public hygiene check (no Relic assets or private paths)
./scripts/public-hygiene-check.sh

# Lint
cargo clippy --workspace --all-targets -- -D warnings

# Unit & integration tests (offline tests run without CoH2 installed;
# tests marked live_* use your local CoH2 install if present)
cargo test --workspace

# Headless determinism soak check (requires local CoH2 install)
cargo run --release -p poz2-cli -- soak-test --verify-determinism --verify-replay
```

## Where to Start

Check [ROADMAP.md](ROADMAP.md), [docs/unit-stats.md](docs/unit-stats.md) (for how live unit stats and combat formulas work), [docs/modding.md](docs/modding.md) (for native mod packs and custom factions), and the [Issues tab](https://github.com/platoon-of-zeroes-2/poz2/issues) for open bugs, rendering/VFX polish, AI improvements, and domain-refactor tasks.
