# Platoon of Zeroes 2 — UI Design System & Craft Standard

This document is the shared visual and interaction contract for both the **in-game Bevy client UI** (`crates/poz2-render`) and the **web platform** (`crates/poz2-web`, `poz2.org`, and its asset-free web encyclopedia). Every screen, modal, and web page should satisfy these rules before shipping.

---

## 1. Domain World & Visual Identity

POZ2 is a World War II real-time tactical strategy engine — not a SaaS analytics dashboard. Every surface, token, and control should feel grounded in a **field operations room and tactical briefing table**:

- **Material World:** Smoked charcoal glass over frontline dioramas, weathered dark gunmetal steel, aged field-manual parchment, matte antique brass (`#c9a65b`), warm ivory ink (`#f7f0db`), muted ordnance slate, and crimson veto/alert stamps.
- **Systemic Color Temperature:** Keep every theme temperature-consistent. Warm surfaces (`Field Manual Parchment`) use warm sepia-charcoal ink, warm hairline dividers, and muted brass/crimson accents — never cold blue-grey borders or neon web-blue highlights.
- **Typography Is the Design:** Clear typographic hierarchy (strong condensed/bold tactical headers, crisp readable body copy, tabular numbers for DPS/ELO/penetration/costs) replaces decorative boxes and borders.

---

## 2. Three Live-Switchable Themes (`Options → UI`)

Every menu and overlay screen shares **one layout and data layer** driven by `UiTheme` tokens so all themes stay 100% synchronized:

1. **Smoked Minimal (Default):** Translucent smoked charcoal rails (`rgba(14, 17, 20, 0.84)`) with razor-thin warm ivory hairlines and antique brass accents so the 17-theme frontline menu slideshow breathes through.
2. **Field Manual Parchment:** Dark minimal navigation paired with warm aged-parchment dossier surfaces — especially crisp for the Encyclopedia, unit comparisons, and match briefings. (The Loadouts dossier is paper in Smoked Minimal too.)
3. **Classic Gunmetal:** Traditional weathered dark CoH2 gunmetal steel chrome (`ui_chrome` 9-slice plates) for players who prefer the classic heavy-metal feel.

---

## 3. Banned "Dashboard / Website" Defaults

Before designing or modifying any screen, explicitly reject these four web-dashboard habits:

1. **No KPI Stat-Card Grids:** Never dump stats into grids of identical bordered boxes (`POPULATION / 15`, `SPEED / 5 m/s`, `ARMOR / 45`). Use compact `[icon] [proportional bar] [tabular number]` rows separated by alignment and spacing.
2. **No `<button>` / Pill-Badge Soup:** Never render game concepts as flat text buttons (`WEHRMACHT`, `VET 1`, `400 MP 50 FU`) when real retail `.sga` game iconography exists. Use clickable faction crests/shields, clickable gold veterancy stars on the unit banner, and real Manpower / Munitions / Fuel / Popcap icons.
3. **No 9-Card Bento Dashboards:** Never dump every feature onto one screen in equal-weight bordered boxes. Use edge-anchored layouts with progressive disclosure (e.g., a clean `MAP VETOES (N/3)` row opening a dedicated **Aerial Map Veto Modal** with real map previews and crimson cross-out stamps).
4. **No Equal Visual Weight:** Every screen gets **one unmistakable primary CTA** (matte antique brass, grounded — never glossy/neon gradients) and quiet secondary controls that stay out of the way until hovered.

---

## 4. Screen Signatures

Each screen should have one immediately recognizable tactical signature:

- **Main Menu & Automatch War Room:** Frontline diorama breathing behind slim smoked rails; clickable CoH2 faction crests (data-driven flex strips ready for additive/modded factions `#59` and multi-subfaction queues `#113`).
- **Aerial Map Veto Modal:** Visual grid of real `_mm.tga` aerial map previews; struck maps dim with a crisp crimson cross-out (`✕`) and `VETOED` stamp.
- **Custom Match Lobby:** Airy 2-column Allies/Axis roster with real country crests, CoH2 commander portraits, crisp aerial map preview, compact Match Rules summary, and grounded matte controls. What a seat can choose is words on a ruled line with a small brass arrow, never a grey box. Sides are swapped by the double arrow between the teams; bulletins on a seat are pictures with a tooltip. The Encyclopedia opens beside the teams, so seats, countdown and Start stay in view.
- **Loadouts (Commanders & Bulletins):** Tight CoH2-style portrait grid paired with a dedicated right-side detail dossier (keeping real CoH2 commander artwork). The dossier is aged paper in both flat themes; armies are picked by their badges, with the name as a tooltip.
- **Interactive Encyclopedia:** Compact dark left roster + hero unit banner (clickable Vet stars + resource icons) + icon-and-bar stat rows + live DPS curve + clean `Dossier | Compare` tab switch, scrolling smoothly for dense units. What changes the figures stands under the banner behind two tabs (`#69`, `#169`). `STANDARD` is what the unit brings along itself: `MEN − 6/6 +`, `COVER OPEN | LIGHT | HEAVY` and its own buffs, each a picture, a name and how long it lasts or what it waits for. `ADVANCED` is what it takes from others or from the ground: the `WEAPON PICKUPS` button, which opens its list over the left of the sheet so the Firepower column is seen to change, `FIRES HALTED | MOVING`, `IN A BUILDING`, and orders and auras. While something there is set, its tab carries a brass mark and says how much (`2 ON`), from behind the other tab too. Between the two units of `Compare` lies the `DUEL SIMULATOR` strip: a range, one brass `SIMULATE DUEL (20x)`, and one bar in two tones, the draws left open between them, with the split above and who won with what left below. A result whose setup has changed is greyed and says so. A passive or a buff that is on has one line under that row, bright while it acts. `poz2-client --encyclopedia` is the same window alone, with `MODS` and `QUIT` in its header.
- **Options:** Five stencil tabs, `UI | Graphics | Gameplay | Audio | Hotkeys`, with a clean separation between **`Options → UI`** (Theme, HUD Layout, UI Scale, Minimap & Icon Scale, 2nd-Monitor TacMap, Colorblind, Battle Log, Wallpaper) and **`Options → Graphics`** (Resolution, Window Mode, Quality Presets including Low/Potato `#149`, Render Scale, Shadows, SSAO, Smoke, Weather, VSync/FPS).
  - What each **Graphics Quality** draws (`graphics_presets.rs`). Shadows, Weather Effects and Smoke & FX follow the preset until they are set by hand, and follow it again when the preset is changed. Everything changes at once except textures, clutter and which props cast shadows: those come with the next map.

    | | Ultra Low / Potato | Low | Medium | High |
    |---|---|---|---|---|
    | Textures of things / of the ground, longest side | 256 / 256 | 512 / 512 | 1024 / 512 | as they are |
    | Ground | two layers, matte | two layers, matte | full | full |
    | Edges (with SSAO off) | FXAA | FXAA | FXAA | MSAA 4x |
    | Glow | off | off | on | on |
    | Shadows | off | off | 2 cascades | 3 cascades |
    | Weather Effects | off | low | medium | high |
    | Smoke & FX | fewest | low | medium | all |
    | Clutter that is only there to look at | 25 % | 60 % | all | all |
    | Minimap | 256 | 256 | 512 | 1024 |

  - **Render Scale** (50, 60, 70, 75, 85, 100 %) shrinks only the battlefield. The HUD, the minimap, text and every click stay at the window's own resolution (`render_scale.rs`).

---

## 5. Micro-Craft & Web (`poz2.org`) Polish Rules

- **Structure vs. Depth:** Use subtle background elevation and whitespace for grouping; reserve 1px hairlines for true section dividers, selected states, and input boundaries (3:1+ contrast).
- **Image Framing:** Frame map thumbnails, unit portraits, and gallery screenshots with a subtle 1px pure-white (`rgba(255,255,255,0.10)` dark) or pure-black (`rgba(0,0,0,0.10)` light) inset outline — never tinted accent borders that bleed color onto artwork.
- **Concentric Geometry:** Keep nested corners mathematically concentric (`outer_radius = inner_radius + padding`) or use crisp 0–2px tactical edges consistently across a screen.
- **Optical Alignment:** Nudge asymmetric icons/glyphs by eye; keep button icon-side padding ~2px tighter than text-side padding; match icon stroke weight to adjacent typography.
- **Web Specifics (`poz2.org` & `#157` Web Encyclopedia):**
  - Scope hover transitions under `@media (hover: hover)` so touch devices never latch hover states.
  - Set `overscroll-behavior: contain` on scrollable modals, drawers, and roster panels.
  - The web encyclopedia shows no art of the original game: armies have geometric emblems, roles the framed signs of staff maps, both drawn in `encyclopedia.js`. Side A is ochre (`#c08a2e`) and side B blue (`#4f8fd0`) in every curve, bar and legend; green and red only say which side is better. Infantry and armor are two charts, never two scales in one.
  - Use `currentColor` on inline SVG icons so hover/active/disabled states recolor cleanly without duplicate assets.
  - Pair condensed military display headings (`Barlow Condensed` / system fallback) with clean UI sans (`Barlow`, as in the client) and `font-variant-numeric: tabular-nums` on every stat table and ladder column.

---

## 6. Mandatory Visual Refinement Loop

Every UI screen and web page ships only after four explicit passes:

1. **Distill:** Cut redundant borders, nested containers, and helper copy until every remaining element earns its pixels.
2. **Quieter:** Demote secondary buttons and metadata so the primary action and artwork lead immediately.
3. **Typeset:** Check font sizes, contrast, no-wrap truncation, and tabular alignment across `1280×720`, `1920×1080`, and `2560×1440` (and `390px` mobile for `poz2.org`).
4. **Critique on Real Renders:** Capture real `--capture-ui` screenshots (or browser captures for `poz2.org`) across themes and inspect every frame by eye — never judge layout by unit tests alone.
