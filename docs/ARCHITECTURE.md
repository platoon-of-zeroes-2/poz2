# POZ2 Architecture & Roadmap

## Core Design Principles

1. **Strict Sim / Render Separation**:
   - `poz2-sim` has zero GPU, windowing, or OS dependencies.
   - Simulation runs at a fixed **8 Hz** tick rate (125 ms/tick, matching CoH2's simulation tick cadence) with deterministic state transitions and seeded PRNG (`ChaCha` / xorshift64*).
   - All player and AI inputs enter exclusively as serializable `SimCommand` messages tagged with `(tick, player_id)`.
2. **Cross-Platform First (Linux & Windows)**:
   - All VFS paths normalize to lowercase forward-slash paths (`attrib/ebps/...`) regardless of host OS.
   - Steam discovery parses `libraryfolders.vdf` on both Linux (`~/.local/share/Steam`, `~/.steam/steam`, Flatpak) and Windows (`C:\Program Files (x86)\Steam`, Registry/env fallback), with `COH2_DIR` / `--coh2-dir` always taking precedence.
   - Future rendering (`poz2-render`) will target `wgpu` (Vulkan on Linux, DX12/Vulkan on Windows) — either directly or via Bevy — so one binary builds cleanly for both OSes.
3. **No-Cheat, Model-Ready AI Architecture**:
   - In vanilla CoH2, higher AI difficulties rely heavily on hidden resource bonuses, faster build rates, and fog-of-war peeking.
   - In POZ2, the simulation enforces **exact parity**:
     - AI players receive the exact same manpower/munitions/fuel income from captured sectors and base trickle.
     - AI players only receive a `PlayerObservation` struct filtered by their team's actual vision/true-sight grid (plus last-known enemy sightings with timestamps).
   - **Two-Tier Hybrid AI**:
     - **Tier 1 — Tactical Micro Controller (runs every tick, <1 ms in Rust)**:
       - Cover evaluation (heavy/light/negative cover directional arcs relative to incoming fire).
       - Suppression & pinning awareness (smoke, flank, or retreat before squad wipe).
       - Vehicle facing & kiting (keep frontal armor toward AT threats, reverse out of snares).
       - Unit preservation (retreat threshold based on model count & health).
     - **Tier 2 — Strategic Commander (runs every 5–15 seconds or on major events, async)**:
       - Pluggable via `CommanderPolicy` / JSON-over-HTTP or stdio IPC.
       - Supports:
         - **Local/Remote LLM Commander** (e.g. Ollama / llama.cpp / OpenAI-compatible endpoint) receiving a compact tactical situation report (sector control, float resources, tech tier, army composition, spotted enemy threats, VP burn rate) and outputting structured operational orders (e.g. `push_sector`, `build_unit`, `tech_up`, `flank_mg`, `hold_cutoff`).
         - **Trained RL / Neural Policy** (ONNX / Candle), trained via self-play on `poz2-sim` running headless at 1,000x+ real time.
         - **Deterministic Heuristic Commander** (fast offline fallback with zero external dependencies).

## Graphics Memory (`poz2-render`)

- **Textures stay in blocks.** Retail's sheets are BC1/2/3. What POZ2 leaves as it was goes to the card in retail's own blocks; what it makes itself (mips, normals split from gloss, roughness maps, the ground's layers) is packed again as it is loaded: BC1 for colour, BC3 for colour with alpha, BC5 for normals, BC7 for surface maps and for whatever else needs three channels (`poz2-art/src/bcn.rs`, `texture_pack.rs`). A card without these blocks gets RGBA8, as before.
- **Armies come with their match** (`unit_sheets.rs`). The menu has none of their textures. A match reads those of the armies in it, on threads that give way to the frames (`frame_threads.rs`), anything else when it is first seen, and the next match lets go of them. Meshes and pictures of the interface go to the card when they are first drawn (`on_first_use.rs`).
- **A map leaves before the next one comes** (`old_battlefield.rs`).
- **Check it** with `poz2-client --fps-bench 10 --map <map>` (`FPS BENCH CARD` adds up what the card holds, by name) and `--fps-bench 10 --memory-tour <map>,<map>` (plays the maps and the menu twice round and compares).

## Milestone Roadmap

- **Milestone 1 (Now): Data Foundation & Headless Sim Skeleton**
  - Cross-platform Steam discovery + `RelicCoH2.module` + SGA v7 reader + VFS (`poz2-vfs`)
  - Relic Chunky v3 parser (`poz2-chunky`)
  - RGD (`AEGD`) attribute parser with `lookup2` key resolution (`poz2-rgd`)
  - SGB terrain heightfield, impassability grid & `.info` capture-point loader (`poz2-map`)
  - Headless deterministic 8 Hz sim + strict fog-of-war `PlayerObservation` + pluggable `PlayerController` trait (`poz2-sim`)
  - CLI inspector & headless sim benchmark (`poz2-cli`)
- **Milestone 2: Core CoH2 Data & Tactical Combat Sim**
  - Full RGD key dictionary extraction & typed blueprint loaders (`ebps`, `sbps`, `weapon`, `racebps`, `abilities`, `cover`)
  - Territory sector graph & supply cutoff mechanics
  - Cover grid, directional armor, true-sight line-of-sight raycasting on real SGB heightfields
  - Squad movement, A* / flow-field pathfinding on SGB impassability, weapon combat, suppression, and retreat
- **Milestone 3: AI Overhaul & Model Commander Bridge**
  - Tactical micro engine (cover seeking, MG flanking, squad preservation, vehicle facing)
  - Async JSON/HTTP AI Model Commander bridge (testable against local LLMs and scripted policies in headless Arena matches)
  - Self-play benchmark suite & replay `.poz2-rec` recorder
- **Milestone 4: Cross-Platform 3D Client (`poz2-render`)**
  - `wgpu` / Bevy 3D viewport on Linux & Windows
  - SGB terrain mesh + splat texture rendering (`rgt`/DDS)
  - Relic `.rgm` / `.abp` 3D unit & prop mesh loader
  - Tactical map overlay, RTS camera, selection boxes, command indicators, and live replay playback
- **Milestone 5: Networking & Multiplayer**
  - Deterministic lockstep P2P / relay netcode (state-hash desync detection every N ticks)
  - LAN & direct-connect lobby for friend groups (no Relic/Steam lobby fragility)
