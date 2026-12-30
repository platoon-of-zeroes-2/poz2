# Platoon of Zeroes 2 — UI Design System & Craft Standard

This document is the shared visual and interaction contract for both the **in-game Bevy client UI** (`crates/poz2-render`) and the **web platform** (`crates/poz2-web`, `poz2.org`, and the upcoming asset-free web encyclopedia). Every screen, modal, and web page should satisfy these rules before shipping.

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
- **Interactive Encyclopedia:** Compact dark left roster + hero unit banner (clickable Vet stars + resource icons) + icon-and-bar stat rows + live DPS curve + clean `Dossier | Duel Sim` tab switch (`#69`), scrolling smoothly for dense units.
- **Options:** Five stencil tabs, `UI | Graphics | Gameplay | Audio | Hotkeys`, with a clean separation between **`Options → UI`** (Theme, HUD Layout, UI Scale, Minimap & Icon Scale, 2nd-Monitor TacMap, Colorblind, Battle Log, Wallpaper) and **`Options → Graphics`** (Resolution, Window Mode, Quality Presets including Low/Potato `#149`, Render Scale, Shadows, SSAO, Smoke, Weather, VSync/FPS).

---

## 5. Micro-Craft & Web (`poz2.org`) Polish Rules

- **Structure vs. Depth:** Use subtle background elevation and whitespace for grouping; reserve 1px hairlines for true section dividers, selected states, and input boundaries (3:1+ contrast).
- **Image Framing:** Frame map thumbnails, unit portraits, and gallery screenshots with a subtle 1px pure-white (`rgba(255,255,255,0.10)` dark) or pure-black (`rgba(0,0,0,0.10)` light) inset outline — never tinted accent borders that bleed color onto artwork.
- **Concentric Geometry:** Keep nested corners mathematically concentric (`outer_radius = inner_radius + padding`) or use crisp 0–2px tactical edges consistently across a screen.
- **Optical Alignment:** Nudge asymmetric icons/glyphs by eye; keep button icon-side padding ~2px tighter than text-side padding; match icon stroke weight to adjacent typography.
- **Web Specifics (`poz2.org` & `#157` Web Encyclopedia):**
  - Scope hover transitions under `@media (hover: hover)` so touch devices never latch hover states.
  - Set `overscroll-behavior: contain` on scrollable modals, drawers, and roster panels.
  - Use `currentColor` on inline SVG icons so hover/active/disabled states recolor cleanly without duplicate assets.
  - Pair condensed military display headings (`Barlow Condensed` / system fallback) with clean UI sans (`Barlow`, as in the client) and `font-variant-numeric: tabular-nums` on every stat table and ladder column.

---

## 6. Mandatory Visual Refinement Loop

Every UI screen and web page ships only after four explicit passes:

1. **Distill:** Cut redundant borders, nested containers, and helper copy until every remaining element earns its pixels.
2. **Quieter:** Demote secondary buttons and metadata so the primary action and artwork lead immediately.
3. **Typeset:** Check font sizes, contrast, no-wrap truncation, and tabular alignment across `1280×720`, `1920×1080`, and `2560×1440` (and `390px` mobile for `poz2.org`).
4. **Critique on Real Renders:** Capture real `--capture-ui` screenshots (or browser captures for `poz2.org`) across themes and inspect every frame by eye — never judge layout by unit tests alone.
