"use strict";
// The encyclopedia. Every figure, curve and duel comes worked out from the server
// (/api/encyclopedia/*); this file only chooses, draws and compares. Nothing that came from the
// address bar or the server is ever parsed as HTML.
(() => {
  const $ = (id) => document.getElementById(id);
  const SVG = "http://www.w3.org/2000/svg";

  // ---------- Building blocks ----------

  function fill(node, attrs, children) {
    for (const [name, value] of Object.entries(attrs || {})) {
      if (value === null || value === undefined || value === false) continue;
      if (name.startsWith("on")) node.addEventListener(name.slice(2), value);
      else node.setAttribute(name, value === true ? "" : value);
    }
    node.append(...children.flat().filter((c) => c !== null && c !== undefined && c !== false));
    return node;
  }
  const el = (tag, attrs, ...children) => fill(document.createElement(tag), attrs, children);
  const svg = (tag, attrs, ...children) => fill(document.createElementNS(SVG, tag), attrs, children);

  // The armies' emblems and the roles' signs are plain geometry, drawn for this page. The signs
  // follow the symbols that staff maps use: a frame, and in it what the unit is.
  const EMBLEMS = {
    soviet: [["path", { d: "M12 2l2.9 7.1 7.6.6-5.8 5 1.8 7.4L12 18.1 5.5 22.1l1.8-7.4-5.8-5 7.6-.6z", fill: "currentColor" }]],
    ostheer: [["path", { d: "M4 3h16v9c0 5-3.5 8-8 10-4.5-2-8-5-8-10z", fill: "none", stroke: "currentColor", "stroke-width": 2 }], ["path", { d: "M8 8l4 3 4-3M8 13l4 3 4-3", fill: "none", stroke: "currentColor", "stroke-width": 2 }]],
    usf: [["circle", { cx: 12, cy: 12, r: 10, fill: "none", stroke: "currentColor", "stroke-width": 2 }], ["path", { d: "M12 5.5l1.7 4.3 4.6.3-3.5 3 1.1 4.5-3.9-2.4-3.9 2.4 1.1-4.5-3.5-3 4.6-.3z", fill: "currentColor" }]],
    okw: [["path", { d: "M12 2l10 10-10 10L2 12z", fill: "none", stroke: "currentColor", "stroke-width": 2 }], ["path", { d: "M12 7.5l4.5 4.5-4.5 4.5L7.5 12z", fill: "currentColor" }]],
    british: [["circle", { cx: 12, cy: 12, r: 10, fill: "none", stroke: "currentColor", "stroke-width": 2 }], ["circle", { cx: 12, cy: 12, r: 6, fill: "none", stroke: "currentColor", "stroke-width": 2 }], ["circle", { cx: 12, cy: 12, r: 2.4, fill: "currentColor" }]],
  };
  const frame = ["rect", { x: 1, y: 1, width: 22, height: 14, fill: "none", stroke: "currentColor", "stroke-width": 1.6 }];
  const SIGNS = {
    infantry: [frame, ["path", { d: "M1 1l22 14M23 1L1 15", stroke: "currentColor", "stroke-width": 1.6 }]],
    team: [frame, ["path", { d: "M12 12V4M8.5 7L12 3.5 15.5 7M8.5 12.5h7", fill: "none", stroke: "currentColor", "stroke-width": 1.6 }]],
    light: [frame, ["path", { d: "M1 15L23 1", stroke: "currentColor", "stroke-width": 1.6 }], ["ellipse", { cx: 12, cy: 8, rx: 6, ry: 3.4, fill: "none", stroke: "currentColor", "stroke-width": 1.6 }]],
    tank: [frame, ["ellipse", { cx: 12, cy: 8, rx: 7, ry: 4, fill: "none", stroke: "currentColor", "stroke-width": 1.6 }]],
    artillery: [frame, ["circle", { cx: 12, cy: 8, r: 3.2, fill: "currentColor" }]],
  };
  const drawn = (shapes, viewBox, name) => svg("svg", { viewBox, class: name, "aria-hidden": "true" }, shapes.map(([tag, attrs]) => svg(tag, attrs)));
  const emblem = (army) => drawn(EMBLEMS[army] || [], "0 0 24 24", "emblem");
  const sign = (roles) => drawn(SIGNS[roles[roles.length - 1]] || [], "0 0 24 16", "sign");

  const plain = (text) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const number = (v, digits = 0) => v.toLocaleString("en-US", { maximumFractionDigits: digits });
  const dps = (v) => v.toLocaleString("en-US", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  const percent = (v) => `${number(v * 100, 1)}%`;
  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

  async function ask(address) {
    let res;
    try {
      res = await fetch(address, { headers: { accept: "application/json" } });
    } catch {
      throw new Error("The site cannot be reached. Try again in a moment.");
    }
    const answer = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(answer.error ? `${answer.error[0].toUpperCase()}${answer.error.slice(1)}.` : "Something went wrong. Try again in a moment.");
    return answer;
  }

  // ---------- What is shown ----------

  const COVER_NAMES = { open: "Open", light: "Light", heavy: "Heavy" };
  const RANGES = [5, 15, 25, 35, 50, "closing"];
  const FIRST = "soviet_conscripts";
  let book = null;
  let byId = new Map();
  const details = new Map();
  const filter = { army: "", role: "", words: [] };
  /// One side is a dossier, two are a comparison. `slot` is the side the list fills.
  let sides = [];
  const opened = new URLSearchParams(location.search);
  let slot = 0;
  let range = 15;
  let fights = 0;

  const unitOf = (side) => byId.get(side.id);
  const fresh = (unit) => ({ id: unit.id, vet: 0, cover: "open", models: unit.base.max_models });

  /// The unit that `key` of an address means. The page that the server wrote knows the units of its
  /// own address, however loosely it names them.
  function resolve(query, key) {
    const id = query.get(key);
    if (byId.has(id)) return byId.get(id);
    return id && id === opened.get(key) ? byId.get(document.querySelector("main").dataset[key]) : null;
  }

  function within(text, least, most, usual) {
    const n = /^\d{1,2}$/.test(text || "") ? Number(text) : NaN;
    return n >= least && n <= most ? n : usual;
  }

  function readAddress() {
    const query = new URLSearchParams(location.search);
    const read = (key, suffix) => {
      const unit = resolve(query, key);
      if (!unit) return null;
      const cover = query.get(`cover${suffix}`);
      const most = unit.base.max_models;
      return {
        id: unit.id,
        vet: within(query.get(`vet${suffix}`), 0, unit.max_vet, 0),
        cover: unit.takes_cover && book.covers.includes(cover) ? cover : "open",
        models: within(query.get(`models${suffix}`), 1, most, most),
      };
    };
    const [a, b, alone] = [read("a", "_a"), read("b", "_b"), read("unit", "")];
    const asked = ["a", "b", "unit"].filter((key) => query.get(key));
    sides = a && b ? [a, b] : [a || b || alone || fresh(byId.get(FIRST) || book.units[0])];
    slot = sides.length - 1;
    const far = query.get("range");
    range = far === "closing" ? far : within(far, 1, 80, 15);
    const missing = asked.length && (asked.includes("unit") && !alone && !(a && b) || asked.some((k) => k !== "unit") && !(a && b));
    problem(missing ? "That link names a unit this encyclopedia does not know." : "");
  }

  function address() {
    const query = new URLSearchParams();
    const write = (side, suffix) => {
      const unit = unitOf(side);
      if (side.vet) query.set(`vet${suffix}`, side.vet);
      if (side.cover !== "open") query.set(`cover${suffix}`, side.cover);
      if (side.models !== unit.base.max_models) query.set(`models${suffix}`, side.models);
    };
    if (sides.length === 2) {
      query.set("a", sides[0].id);
      query.set("b", sides[1].id);
      write(sides[0], "_a");
      write(sides[1], "_b");
      if (range !== 15) query.set("range", range);
    } else {
      query.set("unit", sides[0].id);
      write(sides[0], "");
    }
    return `${location.pathname}?${query}`;
  }

  function problem(text) {
    $("problem").textContent = text;
    $("problem").hidden = !text;
  }

  // ---------- The list ----------

  function pills(box, choices, chosen, choose) {
    box.replaceChildren(...choices.map(([value, text, icon]) =>
      el("button", { type: "button", class: "pill", "aria-pressed": String(value === chosen()), onclick: () => {
        choose(value);
        for (const [i, pill] of [...box.children].entries()) pill.setAttribute("aria-pressed", String(choices[i][0] === chosen()));
      } }, icon, text)));
  }

  function showList() {
    const kept = book.units.filter((u) => (!filter.army || u.army === filter.army) && (!filter.role || u.roles.includes(filter.role)));
    const named = kept.filter((u) => filter.words.every((w) => u.text.includes(w)));
    // No unit is called that: then who carries it?
    const shown = named.length ? named : kept.filter((u) => filter.words.every((w) => `${u.text} ${u.arms}`.includes(w)));
    const chosen = new Set(sides.map((s) => s.id));
    const groups = book.armies.map((army) => [army, shown.filter((u) => u.army === army.id)]).filter(([, units]) => units.length);
    $("list").replaceChildren(...groups.map(([army, units]) => el("section", { "aria-label": army.name },
      el("h3", { class: "roster-army" }, emblem(army.id), army.name),
      el("ul", {}, units.map((u) => el("li", {},
        el("button", { type: "button", class: "roster-unit", "data-id": u.id, "aria-current": chosen.has(u.id) ? "true" : null, onclick: () => pick(u) },
          sign(u.roles), el("span", { class: "roster-name" }, u.name), el("span", { class: "roster-cost" }, u.cost.mp ? number(u.cost.mp) : ""))))))));
    $("count").textContent = shown.length ? `${plural(shown.length, "unit", "units")}, manpower on the right` : "No unit matches. Try fewer filters.";
  }

  function markList() {
    const chosen = new Set(sides.map((s) => s.id));
    for (const button of $("list").querySelectorAll(".roster-unit")) {
      if (chosen.has(button.dataset.id)) button.setAttribute("aria-current", "true");
      else button.removeAttribute("aria-current");
    }
  }

  function openFinder(open) {
    $("browse").setAttribute("aria-expanded", String(open));
    $("browse").textContent = open ? "Close list" : "Browse units";
    $("finder").classList.toggle("open", open);
  }

  function pick(unit) {
    sides[slot] = fresh(unit);
    problem("");
    openFinder(false);
    go();
    if (matchMedia("(max-width: 900px)").matches) $("codex-main").scrollIntoView({ block: "start" });
  }

  function choose(at) {
    slot = at;
    showSides();
    openFinder(true);
    $("unit-search").focus({ preventScroll: !matchMedia("(max-width: 900px)").matches });
  }

  /// The unit to start a comparison with: the same sort, another army, about the same price.
  function rival(unit) {
    const near = (u) => Math.abs(u.cost.mp + 2 * u.cost.fuel - unit.cost.mp - 2 * unit.cost.fuel) + (u.role === unit.role ? 0 : 150);
    const axis = (army) => army === "ostheer" || army === "okw";
    const others = book.units.filter((u) => axis(u.army) !== axis(unit.army) && u.roles.some((r) => unit.roles.includes(r)));
    return others.sort((a, b) => near(a) - near(b) || a.shared.gun.length - b.shared.gun.length)[0] || book.units.find((u) => u.id !== unit.id);
  }

  // ---------- Units in their stance ----------

  function stanceOf(side) {
    const all = details.get(side.id);
    const at = (side.vet * all.covers + book.covers.indexOf(side.cover)) * all.models + (all.models - side.models);
    const stance = all.stances[at];
    return { ...stance, fire: all.fires[stance.fire] };
  }

  /// Damage a second of `curve` at `m` metres.
  function at(fire, curve, m) {
    if (!curve || m > fire.reach) return 0;
    const i = Math.min(m / fire.step, curve.length - 1);
    const low = Math.floor(i);
    return curve[low] + (curve[Math.min(low + 1, curve.length - 1)] - curve[low]) * (i - low);
  }

  function controls(index) {
    const side = sides[index];
    const unit = unitOf(side);
    const change = (what) => { Object.assign(side, what); keepAddress(); showFigures(); };
    const group = (name, choices, chosen, set) => {
      const box = el("div", { class: "pills", role: "group", "aria-label": name });
      pills(box, choices, chosen, set);
      return el("div", { class: "control" }, el("span", { class: "label" }, name), box);
    };
    const ranks = Array.from({ length: unit.max_vet + 1 }, (_, i) => [i, String(i)]);
    const out = el("output", {}, "");
    const count = () => { out.textContent = `${side.models} of ${unit.base.max_models}`; less.disabled = side.models <= 1; more.disabled = side.models >= unit.base.max_models; };
    const step = (by) => { change({ models: side.models + by }); count(); };
    const less = el("button", { type: "button", class: "pill step", "aria-label": "One soldier fewer", onclick: () => step(-1) }, "\u2212");
    const more = el("button", { type: "button", class: "pill step", "aria-label": "One soldier more", onclick: () => step(1) }, "+");
    count();
    return el("div", { class: "controls" },
      group("Veterancy", ranks, () => side.vet, (vet) => change({ vet })),
      unit.takes_cover && group("Cover", book.covers.map((c) => [c, COVER_NAMES[c]]), () => side.cover, (cover) => change({ cover })),
      unit.base.max_models > 1 && el("div", { class: "control" }, el("span", { class: "label" }, "Models"), el("div", { class: "pills" }, less, out, more)),
      !unit.has_ranks && el("p", { class: "control-note" }, (book.source === "retail" ? "This unit has no veterancy bonuses" : "The stand-in tables hold no veterancy bonuses for this unit") + ", so its rank changes nothing here."));
  }

  const armyName = (unit) => book.armies.find((a) => a.id === unit.army).name;

  function cost(unit) {
    const c = unit.cost;
    const parts = [[c.mp, "manpower"], [c.mun, "munitions"], [c.fuel, "fuel"], [c.pop, "population"], [c.secs, "s to build"]];
    return el("p", { class: "unit-cost" }, parts.filter(([v]) => v).map(([v, name]) => el("span", {}, el("strong", {}, number(v)), ` ${name}`)));
  }

  function named(names) {
    const some = names.slice(0, 3);
    const rest = names.length - some.length;
    return some.join(", ") + (rest ? ` and ${plural(rest, "other", "others")}` : "");
  }

  function sharedNote(unit) {
    const { body, gun } = unit.shared;
    if (!body.length && !gun.length) return "";
    const parts = [];
    if (gun.length) parts.push(`the same gun figures as ${named(gun)}`);
    if (body.length) parts.push(`the same health, armor and speed as ${named(body)}`);
    return `Stand-in figures: the tables give this unit ${parts.join(", and ")}.`;
  }

  function copyButton() {
    const button = el("button", { type: "button", class: "btn btn-steel", onclick: async () => {
      const link = location.origin + address();
      let copied = true;
      try {
        await navigator.clipboard.writeText(link);
      } catch {
        const box = el("textarea", { class: "hp", "aria-hidden": "true" });
        box.value = link;
        document.body.append(box);
        box.select();
        copied = document.execCommand("copy");
        box.remove();
      }
      button.textContent = copied ? "Link copied" : "Copy it from the address bar";
      setTimeout(() => { button.textContent = "Copy link"; }, 2000);
    } }, "Copy link");
    return button;
  }

  // ---------- Dossier ----------

  const ROWS = [
    { group: "Cost", name: "Manpower", of: (s, u) => u.cost.mp, low: true },
    { group: "Cost", name: "Munitions", of: (s, u) => u.cost.mun, low: true },
    { group: "Cost", name: "Fuel", of: (s, u) => u.cost.fuel, low: true },
    { group: "Cost", name: "Population", of: (s, u) => u.cost.pop, low: true },
    { group: "Cost", name: "Build time", unit: "s", of: (s, u) => u.cost.secs, low: true },
    { group: "Survival", name: "Squad health", foot: true, of: (s) => s.squad_hp },
    { group: "Survival", name: "Health", vehicle: true, of: (s) => s.squad_hp },
    { group: "Survival", name: "Effective health", title: "Health, counting the hits and the damage that cover and veterancy spare it", of: (s) => s.effective_hp },
    { group: "Survival", name: "Health per model", foot: true, of: (s) => s.hp, digits: 1, blank: true },
    { group: "Survival", name: "Models", foot: true, of: (s) => s.models, blank: true },
    { group: "Survival", name: "Front armor", of: (s) => s.front, digits: 1 },
    { group: "Survival", name: "Rear armor", of: (s) => s.rear, digits: 1 },
    { group: "Survival", name: "Target size", title: "How easy it is to hit: smaller is better", of: (s) => s.size, digits: 2, low: true },
    { group: "Survival", name: "Speed", unit: "m/s", of: (s) => s.speed, digits: 1 },
    { group: "Survival", name: "Sight", unit: "m", of: (s) => s.sight, digits: 1 },
    { group: "Survival", name: "Reinforce cost", unit: "MP", foot: true, of: (s) => (s.reinforce ? s.reinforce.mp : 0), low: true },
    { group: "Survival", name: "Reinforce time", unit: "s", foot: true, of: (s) => (s.reinforce ? s.reinforce.secs : 0), digits: 1, low: true },
  ];
  const fits = (row, unit) => (!row.foot || !unit.vehicle) && (!row.vehicle || unit.vehicle);
  const written = (row, v) => number(v, row.digits || 0) + (row.unit ? `${row.unit === "%" ? "" : " "}${row.unit}` : "");

  function bar(share, name) {
    const inner = el("span", { class: `bar-fill ${name || ""}` });
    inner.style.width = `${Math.min(Math.max(share, 0), 1) * 100}%`;
    return el("span", { class: "bar", "aria-hidden": "true" }, inner);
  }

  /// The most any unit of the same kind has of it, as it is fielded.
  function most(row, vehicle) {
    row.most = row.most || {};
    row.most[vehicle] = row.most[vehicle] || Math.max(...book.units.filter((u) => u.vehicle === vehicle).map((u) => row.of(u.base, u)), 1e-6);
    return row.most[vehicle];
  }

  function showSurvival(stance, unit) {
    const rows = ROWS.filter((row) => row.group === "Survival" && fits(row, unit)).filter((row) => row.of(stance, unit) > 0);
    $("survival").replaceChildren(...rows.map((row) => {
      const v = row.of(stance, unit);
      return el("div", { class: "figure-row" }, el("dt", { title: row.title }, row.name), el("dd", {}, bar(v / most(row, unit.vehicle)), el("span", { class: "figure" }, written(row, v))));
    }));
  }

  function showGuns(stance, unit) {
    const { fire } = stance;
    if (!fire.guns.length) {
      $("guns").replaceChildren(el("p", { class: "quiet" }, "Unarmed."));
      return;
    }
    $("guns").replaceChildren(...fire.guns.map((gun) => {
      const row = (name, values) => el("tr", {}, el("th", { scope: "row" }, name), values.map((v) => el("td", {}, v)));
      const facts = [
        ["Damage", number(gun.damage, 1)],
        ["Range", `${number(gun.range, 1)} m`],
        ["Cooldown", `${number(gun.cooldown, 2)} s`],
        ["Reload", gun.reload ? `${number(gun.reload, 2)} s` : ""],
        ["Magazine", gun.magazine > 1 ? number(gun.magazine) : ""],
        ["Blast radius", gun.blast ? `${number(gun.blast, 1)} m` : ""],
      ];
      return el("div", { class: "gun" },
        el("h4", {}, gun.count > 1 ? `${gun.count} \u00d7 ${gun.name}` : gun.name),
        gun.indirect ? el("p", { class: "quiet" }, "Fires by barrage: its shells land by scatter, so it has no accuracy.") : el("table", { class: "bands" },
          el("thead", {}, el("tr", {}, el("td", {}), ["Near", "Mid", "Far"].map((band, i) => el("th", { scope: "col" }, band, " ", el("small", {}, `${number(gun.bands[i], 1)} m`))))),
          el("tbody", {}, row("Accuracy", gun.accuracy.map(percent)), row("Penetration", gun.penetration.map((v) => number(v, 1))))),
        el("dl", { class: "gun-facts" }, facts.filter(([, v]) => v).map(([name, v]) => el("div", {}, el("dt", {}, name), el("dd", {}, v)))));
    }));
  }

  // ---------- Comparison ----------

  const gunOf = (s) => s.fire.guns[0];
  const band = (key, i) => (s) => (gunOf(s) && !gunOf(s).indirect ? gunOf(s)[key][i] : 0);
  const FIRE_ROWS = [
    { name: "Range", unit: "m", of: (s) => s.fire.reach, digits: 1 },
    { name: "Damage per hit", of: (s) => (gunOf(s) ? gunOf(s).damage : 0), digits: 1 },
    ...["near", "mid", "far"].map((name, i) => ({ name: `Accuracy, ${name}`, unit: "%", of: (s) => band("accuracy", i)(s) * 100, digits: 1, blank: true })),
    ...["near", "mid", "far"].map((name, i) => ({ name: `Penetration, ${name}`, of: band("penetration", i), digits: 1, blank: true })),
    { name: "Cooldown", unit: "s", of: (s) => (gunOf(s) ? gunOf(s).cooldown : 0), digits: 2, low: true },
    { name: "Reload", unit: "s", of: (s) => (gunOf(s) ? gunOf(s).reload : 0), digits: 2, low: true },
    ...[10, 20, 35].map((m) => ({ name: `DPS to infantry at ${m} m`, of: (s) => at(s.fire, s.fire.infantry, m), digits: 1 })),
    ...[10, 20, 35].map((m) => ({ name: `DPS to armor at ${m} m`, of: (s) => at(s.fire, s.fire.armor, m), digits: 1 })),
  ].map((row) => ({ ...row, group: "Firepower" }));

  function showComparison(stances) {
    const units = sides.map(unitOf);
    const nodes = [];
    let group = "";
    for (const row of [...ROWS, ...FIRE_ROWS]) {
      // "Squad health" and "Health" are one row when a squad meets a tank.
      if (row.vehicle && !units.every((u) => u.vehicle)) continue;
      if (row.foot && units.every((u) => u.vehicle)) continue;
      const values = stances.map((s, i) => (row.foot && row.name !== "Squad health" && units[i].vehicle ? 0 : row.of(s, units[i])));
      if (!values[0] && !values[1]) continue;
      if (row.group !== group) {
        group = row.group;
        nodes.push(el("h3", { class: "sub-title" }, group));
      }
      const top = Math.max(...values);
      // What nobody would notice in a fight is no advantage.
      const same = Math.abs(values[0] - values[1]) <= 0.01 * top;
      // No cooldown, no soldiers: it has none, which is neither better nor worse.
      const absent = row.blank || (row.low && row.group !== "Cost");
      const judged = !same && !(absent && values.some((v) => !v));
      const verdict = (i) => (judged ? ((values[i] > values[1 - i]) !== Boolean(row.low) ? "better" : "worse") : "even");
      const cell = (i) => el("div", { class: `versus-value side-${i} ${verdict(i)}` },
        el("span", { class: "figure" }, absent && !values[i] ? "\u2013" : written(row, values[i]), judged && verdict(i) === "better" && el("span", { class: "unseen" }, " (better)")),
        bar(values[i] / top, verdict(i)));
      nodes.push(el("div", { class: "versus-row" }, cell(0), el("div", { class: "versus-name", title: row.title }, row.name), cell(1)));
    }
    $("compare-rows").replaceChildren(...nodes);
  }

  // ---------- Curves ----------

  function steps(top, about) {
    const raw = top / about;
    const size = 10 ** Math.floor(Math.log10(raw));
    const step = [1, 2, 2.5, 5, 10].find((m) => m * size >= raw) * size;
    return Array.from({ length: Math.ceil(top / step - 1e-6) + 1 }, (_, i) => i * step);
  }

  let lines = [];
  function drawChart(box, key, title) {
    const width = Math.max(box.clientWidth, 200);
    const height = 250;
    const pad = { left: 44, right: 14, top: 12, bottom: 34 };
    const caption = el("figcaption", {}, el("strong", {}, title), el("span", {}, "Damage per second"));
    const has = lines.map((l) => (l.fire[key] || []).some((v) => v > 0));
    if (!has.some(Boolean)) {
      box.replaceChildren(caption, el("p", { class: "quiet" }, lines.some((l) => l.indirect)
        ? "Nothing to draw: shells fired by barrage land by scatter, not by aim."
        : "Nothing to draw: no direct fire that hurts this target."));
      return;
    }
    const far = Math.ceil(Math.max(...lines.map((l) => l.fire.reach)) / 10) * 10;
    const ticks = steps(Math.max(...lines.flatMap((l) => l.fire[key] || [0])), 4);
    const top = ticks[ticks.length - 1];
    const x = (m) => pad.left + (m / far) * (width - pad.left - pad.right);
    const y = (v) => height - pad.bottom - (v / top) * (height - pad.top - pad.bottom);
    const every = far > 60 ? 20 : 10;
    const metres = Array.from({ length: Math.floor(far / every) + 1 }, (_, i) => i * every);
    const draw = svg("svg", { viewBox: `0 0 ${width} ${height}`, width, height, class: "plot", role: "img", tabindex: 0,
      "aria-label": `${title}: ${lines.map((l) => `${l.name} ${dps(at(l.fire, l.fire[key], 0))} damage per second at 0 m, ${dps(at(l.fire, l.fire[key], l.fire.reach))} at ${number(l.fire.reach)} m`).join("; ")}. Arrow keys read it metre by metre.` },
    ticks.map((v) => svg("line", { class: v ? "grid-line" : "axis-line", x1: pad.left, x2: width - pad.right, y1: y(v), y2: y(v) })),
    ticks.map((v) => svg("text", { class: "tick", x: pad.left - 8, y: y(v) + 4, "text-anchor": "end" }, number(v, 2))),
    metres.map((m) => svg("text", { class: "tick", x: x(m), y: height - 12, "text-anchor": "middle" }, m === metres[metres.length - 1] ? `${m} m` : String(m))));
    lines.forEach((l, i) => {
      if (!has[i]) return;
      const points = l.fire[key].map((v, n) => `${x(n * l.fire.step).toFixed(1)},${y(v).toFixed(1)}`);
      const last = points[points.length - 1].split(",");
      draw.append(svg("polyline", { class: `curve side-${l.side}`, points: points.join(" ") }), svg("circle", { class: `dot side-${l.side}`, cx: last[0], cy: last[1], r: 4 }));
    });
    const cross = svg("line", { class: "cross", y1: pad.top, y2: height - pad.bottom });
    const dots = lines.map((l) => svg("circle", { class: `dot side-${l.side}`, r: 5 }));
    const reading = svg("g", { visibility: "hidden" }, cross, dots);
    draw.append(reading);
    const tip = el("div", { class: "tip", role: "status", hidden: true });
    let now = null;
    const read = (m) => {
      now = Math.min(Math.max(m, 0), far);
      reading.setAttribute("visibility", "visible");
      cross.setAttribute("x1", x(now));
      cross.setAttribute("x2", x(now));
      lines.forEach((l, i) => {
        dots[i].setAttribute("cx", x(now));
        dots[i].setAttribute("cy", y(at(l.fire, l.fire[key], now)));
        dots[i].setAttribute("visibility", now <= l.fire.reach && has[i] ? "inherit" : "hidden");
      });
      tip.replaceChildren(el("strong", {}, `${now} m`), ...lines.map((l) =>
        el("span", { class: "tip-line" }, el("i", { class: `swatch side-${l.side}` }), now <= l.fire.reach ? dps(at(l.fire, l.fire[key], now)) : "out of range", lines.length > 1 && ` ${l.name}`)));
      tip.hidden = false;
      const room = box.clientWidth - tip.offsetWidth;
      tip.style.left = `${Math.max(0, Math.min(x(now) > width / 2 ? x(now) - tip.offsetWidth - 12 : x(now) + 12, room))}px`;
    };
    const leave = () => { now = null; tip.hidden = true; reading.setAttribute("visibility", "hidden"); };
    const point = (e) => {
      const at = draw.getBoundingClientRect();
      read(Math.round(((e.clientX - at.left - pad.left) / (width - pad.left - pad.right)) * far));
    };
    draw.addEventListener("pointermove", point);
    draw.addEventListener("pointerdown", point);
    draw.addEventListener("pointerleave", leave);
    draw.addEventListener("blur", leave);
    draw.addEventListener("keydown", (e) => {
      const by = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
      if (!by) return;
      e.preventDefault();
      read(now === null ? 0 : now + by);
    });
    box.replaceChildren(caption, el("div", { class: "plot-box" }, draw, tip));
  }

  const armorTitle = () => `Against medium armor (${number(book.targets.armor.armor)})`;

  function showCurves(stances) {
    lines = stances.map((s, i) => ({ side: i, name: unitOf(sides[i]).name, fire: s.fire, indirect: unitOf(sides[i]).indirect }));
    // The same unit twice still needs telling apart.
    if (lines.length === 2 && lines[0].name === lines[1].name) lines.forEach((l, i) => { l.name += i ? " (B)" : " (A)"; });
    $("legend").hidden = lines.length < 2;
    $("legend").replaceChildren(...lines.map((l) => el("span", {}, el("i", { class: `swatch side-${l.side}` }), l.name)));
    $("blast-note").hidden = !stances.some((s) => s.fire.guns.some((g) => g.blast && !g.indirect));
    drawCharts();
    const far = Math.max(...lines.map((l) => l.fire.reach));
    const rows = Array.from({ length: Math.floor(far / 5) + 1 }, (_, i) => i * 5);
    const cell = (l, key, m) => el("td", {}, m <= l.fire.reach ? dps(at(l.fire, l.fire[key], m)) : "\u2013");
    const head = (what) => lines.map((l) => el("th", { scope: "col" }, lines.length > 1 ? `${l.name}, ${what}` : what));
    $("curve-table").replaceChildren(el("table", { class: "ladder" },
      el("thead", {}, el("tr", {}, el("th", { scope: "col" }, "Range"), head("infantry"), head("medium armor"))),
      el("tbody", {}, rows.map((m) => el("tr", {}, el("td", {}, `${m} m`), lines.map((l) => cell(l, "infantry", m)), lines.map((l) => cell(l, "armor", m)))))));
  }

  function drawCharts() {
    if (!lines.length || $("curves").hidden) return;
    drawChart($("chart-infantry"), "infantry", "Against infantry");
    if (book.targets.armor) drawChart($("chart-armor"), "armor", armorTitle());
  }

  // ---------- Duel ----------

  function showRanges() {
    const choices = RANGES.includes(range) ? RANGES : [...[range, ...RANGES.slice(0, -1)].sort((a, b) => a - b), "closing"];
    pills($("duel-range"), choices.map((m) => [m, m === "closing" ? "Closing in" : `${m} m`]), () => range, (m) => { range = m; keepAddress(); forgetDuel(); });
  }

  function forgetDuel() {
    fights += 1;
    $("duel-result").replaceChildren();
    $("fight").disabled = false;
    $("fight").textContent = "Simulate duel (20\u00d7)";
  }

  async function fight() {
    forgetDuel();
    const mine = fights;
    const button = $("fight");
    button.disabled = true;
    button.textContent = "Fighting\u2026";
    const query = new URLSearchParams({ a: sides[0].id, b: sides[1].id, range });
    sides.forEach((side, i) => {
      const name = "ab"[i];
      query.set(`vet_${name}`, side.vet);
      query.set(`cover_${name}`, side.cover);
      query.set(`models_${name}`, side.models);
    });
    let shown;
    try {
      shown = duelReport(await ask(`/api/encyclopedia/duel?${query}`));
    } catch (e) {
      shown = [el("p", { class: "form-error" }, e.message)];
    }
    // Something else was chosen in the meantime: nobody asked for this any more.
    if (mine !== fights) return;
    button.disabled = false;
    button.textContent = "Simulate duel (20\u00d7)";
    $("duel-result").replaceChildren(...shown);
  }

  function duelReport(r) {
    const same = r.a.name === r.b.name;
    const names = [r.a.name + (same ? " (A)" : ""), r.b.name + (same ? " (B)" : "")];
    const both = [r.a, r.b];
    const ahead = r.a.wins === r.b.wins ? null : r.a.wins > r.b.wins ? 0 : 1;
    const headline = ahead === null
      ? r.draws === r.fights ? "No winner in any fight" : `Even: ${r.a.wins} wins each`
      : `${names[ahead]}: ${both[ahead].wins} of ${r.fights} won`;
    const colour = (won) => ({ a: "side-0", b: "side-1" })[won] || "drawn";
    const order = { a: 0, draw: 1, b: 2 };
    const rounds = [...r.rounds].sort((x, y) => order[x.won] - order[y.won]);
    const facts = (s) => [
      ["Wins", `${s.wins} of ${r.fights}`],
      ["Left when it wins", s.wins ? (s.models > 1 ? `${number(s.models_left, 1)} of ${s.models} models` : `${number(s.health_left * 100)}% health`) : "\u2013"],
      ["Damage dealt", number(s.damage)],
      ["Shots that hit", s.shots ? `${number(s.hits)} of ${number(s.shots)}` : "none fired"],
      ["Suppressed", s.suppressed ? plural(s.suppressed, "fight", "fights") : "never"],
    ];
    return [
      el("p", { class: "duel-verdict" }, headline),
      el("div", { class: "duel-share", "aria-hidden": "true" }, rounds.map((x) => el("span", { class: colour(x.won), title: `${x.won === "draw" ? "Draw" : names[order[x.won] / 2]} after ${number(x.secs)} s` }))),
      el("p", { class: "legend" }, el("span", {}, el("i", { class: "swatch side-0" }), `${names[0]} ${r.a.wins}`), r.draws > 0 && el("span", {}, el("i", { class: "swatch drawn" }), plural(r.draws, "draw", "draws")), el("span", {}, el("i", { class: "swatch side-1" }), `${names[1]} ${r.b.wins}`)),
      el("div", { class: "duel-sides" }, both.map((s, i) => el("div", {}, el("h3", {}, names[i]),
        el("dl", { class: "gun-facts" }, facts(s).map(([name, v]) => el("div", {}, el("dt", {}, name), el("dd", {}, v)))),
        s.barrage_only && el("p", { class: "quiet" }, "Its weapon fires only where it is told to, so it does not shoot in a duel.")))),
      el("p", { class: "quiet" }, `${r.range === null ? "Closing in from 35 m" : `At ${r.range} m`}. A fight lasted ${number(r.secs)} s on average.`),
    ];
  }

  // ---------- The page ----------

  function unitHead(index, level, id) {
    const unit = unitOf(sides[index]);
    return [emblem(unit.army), el("div", { class: "unit-title" },
      el(level, { class: "plate-title keep-case", id }, unit.name),
      el("p", { class: "unit-role" }, sign(unit.roles), `${armyName(unit)}, ${unit.role.toLowerCase()}`))];
  }

  /// Everything that depends on which units are shown.
  function showSides() {
    const two = sides.length === 2;
    $("dossier").hidden = two;
    $("compare").hidden = !two;
    $("duel").hidden = !two;
    if (two) {
      const head = (i) => el("div", { class: `versus-side side-${i}`, "aria-current": slot === i ? "true" : null },
        el("div", { class: "unit-head" }, unitHead(i, "h2")),
        el("button", { type: "button", class: "btn-change", "aria-label": `Change ${unitOf(sides[i]).name}`, onclick: () => choose(i) }, slot === i ? "Pick another from the list" : "Change"),
        cost(unitOf(sides[i])),
        sharedNote(unitOf(sides[i])) && el("p", { class: "stand-in" }, sharedNote(unitOf(sides[i]))),
        controls(i));
      $("versus").replaceChildren(el("div", { class: "unit-actions" }, copyButton(),
        el("button", { type: "button", class: "btn btn-steel", onclick: () => { sides.reverse(); go(); } }, "Swap sides"),
        el("button", { type: "button", class: "btn btn-text", onclick: () => { sides = [sides[0]]; slot = 0; go(); } }, "Close comparison")), head(0), head(1));
      showRanges();
      forgetDuel();
    } else {
      const unit = unitOf(sides[0]);
      $("dossier-head").replaceChildren(...unitHead(0, "h2", "dossier-name"), el("div", { class: "unit-actions" },
        el("button", { type: "button", class: "btn btn-brass", onclick: () => { sides = [sides[0], fresh(rival(unit))]; slot = 1; go(); } }, "Compare"), copyButton()), cost(unit));
      $("dossier-controls").replaceChildren(controls(0));
      $("dossier-shared").textContent = sharedNote(unit);
      $("dossier-shared").hidden = !sharedNote(unit);
    }
    document.title = `${sides.map((s) => unitOf(s).name).join(" vs ")} | POZ2 Encyclopedia`;
    markList();
    $("curves").hidden = false;
    showFigures();
  }

  /// Everything that depends on the rank, the cover and the losses.
  function showFigures() {
    const stances = sides.map(stanceOf);
    if (sides.length === 2) {
      showComparison(stances);
      forgetDuel();
    } else {
      showSurvival(stances[0], unitOf(sides[0]));
      showGuns(stances[0], unitOf(sides[0]));
    }
    showCurves(stances);
  }

  const keepAddress = () => history.replaceState(null, "", address());

  let shows = 0;
  async function show() {
    shows += 1;
    const mine = shows;
    const wanted = sides.filter((s) => !details.has(s.id));
    try {
      await Promise.all(wanted.map(async (s) => details.set(s.id, await ask(`/api/encyclopedia/units/${encodeURIComponent(s.id)}`))));
    } catch (e) {
      if (mine === shows) problem(e.message);
      return;
    }
    if (mine === shows) showSides();
  }

  function go() {
    history.pushState(null, "", address());
    show();
  }

  async function start() {
    try {
      book = await ask("/api/encyclopedia/units");
    } catch (e) {
      $("count").textContent = "";
      problem(e.message);
      return;
    }
    byId = new Map(book.units.map((u) => [u.id, u]));
    for (const u of book.units) {
      u.text = plain(`${u.name} ${u.role} ${armyName(u)} ${u.army}`);
      u.arms = plain(u.fire.guns.map((g) => g.name).join(" "));
    }
    pills($("armies"), [["", "All"], ...book.armies.map((a) => [a.id, a.name])], () => filter.army, (army) => { filter.army = army; showList(); });
    pills($("roles"), [["", "All"], ...book.roles.map((r) => [r.id, r.name])], () => filter.role, (role) => { filter.role = role; showList(); });
    $("unit-search").addEventListener("input", () => {
      filter.words = plain($("unit-search").value).split(/\s+/).filter(Boolean);
      showList();
    });
    $("browse").addEventListener("click", () => openFinder($("browse").getAttribute("aria-expanded") !== "true"));
    $("fight").addEventListener("click", fight);
    addEventListener("popstate", () => { readAddress(); show(); });
    let wide = innerWidth;
    addEventListener("resize", () => { if (innerWidth !== wide) { wide = innerWidth; drawCharts(); } });
    readAddress();
    showList();
    await show();
    // A link may mean a unit far down the list.
    const chosen = $("list").querySelector("[aria-current]");
    if (chosen) $("list").scrollTop += chosen.getBoundingClientRect().top - $("list").getBoundingClientRect().top - $("list").clientHeight / 2;
  }
  start();
})();
