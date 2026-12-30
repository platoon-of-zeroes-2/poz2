# Contributing to Platoon of Zeroes 2 (`poz2`)

Thanks for helping build **Platoon of Zeroes 2** — an open-source Rust RTS engine (`GPL-3.0-or-later`) written from scratch compatible with your own local copy of *Company of Heroes 2*.

---

## 1. Golden Rules

1. **Original code & no proprietary assets (non-negotiable):**
   - **Never** commit copyrighted *Company of Heroes 2* game files (`.sga`, `.rgd`, `.rgm`, `.rga`, `.rgo`, `.sgb`, `.ucs`, `.gfx`, `.smf`, `.bsc`), extracted textures/audio/models, raw replays containing personal info, or copied proprietary code.
   - POZ2 reads game assets **live at runtime** from each player's own Steam installation.
2. **Public hygiene:**
   - Never commit personal usernames, home-folder paths, private domains, LAN IPs, or secrets.
   - Always run `./scripts/public-hygiene-check.sh` before opening a PR (CI enforces this automatically).
3. **Cross-OS lockstep determinism (`poz2-sim` & `poz2-map`):**
   - Multiplayer runs deterministic lockstep across **Linux and Windows**.
   - Never use platform-dependent `std` transcendental math (`sin`, `cos`, `sin_cos`, `atan2`, `hypot`, `exp`, `ln`, `powf`, etc.) inside `poz2-sim` or `poz2-map` — always use `poz2_map::portable_math` (`clippy.toml` enforces this!).
   - Never iterate `HashMap`/`HashSet` in ways that affect simulation order (use `BTreeMap`/`BTreeSet` or sort deterministically).
4. **Domain naming:**
   - Name new files and modules by domain/feature (e.g. `turret_laying.rs`, `desync_recovery.rs`), never by milestone numbers (`m<N>*`).
5. **License:**
   - All contributions are licensed under **`GPL-3.0-or-later`** (see [LICENSE](LICENSE)).

---

## 2. Local Setup (Windows & Linux)

### Prerequisites
- [Rust (stable)](https://rustup.rs/) — Edition 2024
- Git & GitHub CLI (`gh`)
- Your own legal Steam copy of *Company of Heroes 2* (only needed to run the graphical client and local retail-asset tests; all core simulation, networking, replay, and web crates build and test **without** CoH2 installed).
- **Linux additional system packages (Debian/Ubuntu):**
  ```bash
  sudo apt-get install -y pkg-config libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev
  ```

### Clone & Build
```bash
git clone https://github.com/platoon-of-zeroes/poz2.git
cd poz2

# Fast compile & lint check (works with or without CoH2 installed)
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p poz2-net --features p2p --all-targets -- -D warnings

# Run the client (auto-detects your Steam CoH2 install, or pass --coh2-dir)
cargo run --release -p poz2-render --bin poz2-client
```

> **Note on retail-asset tests:** Roughly 4,700+ unit tests run anywhere with zero game files. A subset of parity/rendering tests inspect your local Steam CoH2 archives (`AttribArchive.sga`, maps, meshes) — those run locally on developer machines with CoH2 installed and are skipped on GitHub's cloud runners.

---

## 3. Pull Request Workflow

`main` is protected by branch rulesets — all changes land via **small, focused Pull Requests**:

1. Branch from up-to-date `main`:
   ```bash
   git checkout main && git pull
   git checkout -b fix/short-topic-name
   ```
2. Keep each PR focused on **one bug, one feature, or one faction audit** so reviews are fast and two contributors never collide.
3. Run checks locally before pushing:
   ```bash
   bash scripts/public-hygiene-check.sh
   cargo clippy --workspace --all-targets -- -D warnings
   cargo clippy -p poz2-net --features p2p --all-targets -- -D warnings
   cargo test -p poz2-sim -p poz2-map -p poz2-net --features p2p
   cargo run --release -p poz2-cli -- soak-test --full --verify-determinism --verify-replay
   ```
4. Open a PR targeting `main` and fill out the PR checklist. GitHub Actions automatically verifies:
   - Public-export hygiene
   - Linux `clippy` (including `portable_math` determinism lints) and asset-free tests
   - Windows MSVC compile check
   - **Cross-OS Linux vs. Windows lockstep determinism** (exact 64-bit state-hash comparison)

---

## 4. Workspace Map

| Crate | Purpose |
| --- | --- |
| `crates/poz2-sim` | Pure-Rust deterministic battle simulation, unit stats, combat physics & AI (zero Bevy dependency) |
| `crates/poz2-map` | Map loader, navgrid/cover solids & portable cross-OS math (`portable_math`) |
| `crates/poz2-net` | Lockstep multiplayer protocol, LAN/P2P host, session server, matchmaker, friends & ladder |
| `crates/poz2-render` | Bevy 0.20 3D renderer, HUD, Lobby, War Room, audio & input (`poz2-client`) |
| `crates/poz2-replay` | `.pz2rec` replay format, scrubbing, highlights & fair-play auditing |
| `crates/poz2-web` | Public website (`poz2.org`), Steam OpenID linking, ladder & release manifest service |
| `crates/poz2-cli` | Headless soak tests, AI benchmarks, replay tools & local retail parity audits |
| `crates/poz2-art` / `poz2-vfs` / `poz2-rgd` / `poz2-chunky` | Read-only runtime parsers for local `.sga` / `.rgd` / `.rgm` / `.gfx` files |

---

## 5. How to Coordinate Parity & Feature Work

- **Check open [Issues](https://github.com/platoon-of-zeroes/poz2/issues)** before starting — parity work is organized into:
  1. **Laws of Physics** (shared global rules: directional cover, retreat buffs, pinning, indirect scatter/reveal, vehicle penetration/turrets, CP XP).
  2. **Faction-by-Faction Behavioral Parity** (Soviets, Wehrmacht, OKW, US Forces, British Forces) — independent per-faction checklists so multiple contributors (and AI coding agents) can work in parallel without merge conflicts.
- **Classic Parity ("Phoenix Patch") first:** Default gameplay aims for accurate 1:1 *Company of Heroes 2* behavior. Creative balance changes, Battlegroups, and new community factions belong in [`docs/plans/future-balance-mod-ideas.md`](docs/plans/future-balance-mod-ideas.md) and future optional rulesets/mods.
- **Using AI coding agents?** Totally welcome — just make sure your agent follows the golden rules above, verifies every fix with real behavioral tests (not just static table checks), and passes all CI gates before opening a PR.
