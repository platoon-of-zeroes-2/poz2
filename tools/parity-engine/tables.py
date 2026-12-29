"""Table freshness: derive each embedded RETAIL_* table from the archive and compare.

A table rule in `parity/rules/tables.toml` names a table, the function here that derives it,
and whether the derivation covers the whole table or only checks the rows that are there.
`rows` derivations cannot tell that a row is missing, because the rule that picked the rows
lives in Rust; the report says so.
"""

import re
from collections import namedtuple

from graph import EXPOSURE_WEIGHT, required_upgrades
from ledger import load_rules
from poz2_source import Call, Name
from retail_model import children, get, is_table, refs, stem_of, walk

# rows: key -> tuple of values. weight_of: key -> archive path, for exposure.
Derived = namedtuple("Derived", "columns rows origin")
Result = namedtuple("Result", "name crate site rule table_rows retail_rows stale missing extra origin columns error")

# A missing row counts only for a blueprint players meet.
IN_PLAY = ("core_roster", "commander_unit", "map_prop")


def leaf(value):
    return value.leaf if isinstance(value, Name) else value


def same(a, b, tolerance=0.006):
    if isinstance(a, Call) and a.name == "Some":
        a = a[0]
    if isinstance(a, bool) or isinstance(b, bool):
        return bool(a) == bool(b)
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= max(tolerance, abs(b) * 1e-3)
    return leaf(a) == leaf(b)


class Deriver:
    """Retail side of every table. Each method returns a `Derived`."""

    def __init__(self, retail, graph):
        self.retail = retail
        self.graph = graph

    # -- shared readers -----------------------------------------------------

    def loadout(self, squad_path):
        """Entity paths of a squad's soldiers or hull, in file order."""
        out = []
        units = get(self.retail.table(squad_path), "squad_loadout_ext", "unit_list")
        for unit in children(units):
            count = get(unit, "num") or 0
            found = self.retail.resolve("ebps", get(unit, "type"))
            if found:
                out.append((found[0], int(count)))
        return out

    def squads(self, playable=True):
        return self.graph.reachable("sbps", playable=playable)

    def hull(self, squad_path):
        """The entity that carries weapons or gives the squad its body."""
        units = self.loadout(squad_path)
        for path, _ in units:
            types = [v for _, v in walk(get(self.retail.table(path), "type_ext", "unit_type_list") or ())]
            if "team_weapon" in types:
                return path
        return units[0][0] if units else None

    def is_vehicle(self, squad_path):
        hull = self.hull(squad_path)
        return bool(hull) and "/vehicles/" in hull

    def optional(self, path):
        """Records a table may leave out: aircraft, and the commanders of the Theater of War missions."""
        if "_tow_" in path:
            return True
        hull = path.startswith("sbps/") and self.hull(path)
        return bool(hull) and get(self.retail.table(hull), "flight_ext") is not None

    def _props(self, *folders):
        return [p for p in self.retail.paths("ebps/") if p.startswith(folders)]

    @staticmethod
    def _rows(pairs):
        rows, origin = {}, {}
        for key, values, path in pairs:
            if key not in rows:
                rows[key], origin[key] = values, path
        return rows, origin

    def _crush(self, table):
        """The lightest crusher that flattens it."""
        impass = get(table, "impass_ext")
        for flag, tier in (("light_crush", "Light"), ("medium_crush", "Medium"), ("heavy_crush", "Heavy")):
            if get(impass, flag) is False:
                return tier
        return "Uncrushable"

    # -- map tables -----------------------------------------------------------

    COVER_LEVEL = {"tp_light": 1, "tp_heavy": 2, "tp_defcover": 2}

    def prop_cover(self):
        pairs = []
        for path in self._props("ebps/environment/"):
            if "/buildings/" in path:
                continue
            level = self.COVER_LEVEL.get(get(self.retail.table(path), "obj_cover_ext", "cover_type"))
            if level:
                pairs.append((stem_of(path), (level,), path))
        return Derived(("cover level",), *self._rows(pairs))

    def prop_cover_sides(self):
        """Props whose cover is not the usual kind, a side that stops shots."""
        pairs = []
        for path in self._props("ebps/environment/"):
            cover = get(self.retail.table(path), "obj_cover_ext")
            if "/buildings/" in path or get(cover, "cover_type") not in self.COVER_LEVEL:
                continue
            flags = (get(cover, "is_cover_directional") is True, get(cover, "is_shoot_through") is True)
            pairs.append((stem_of(path), flags, path))
        rows, origin = self._rows(pairs)
        rows = {stem: flags for stem, flags in rows.items() if flags != (True, False)}
        return Derived(("has a side", "lets shots through"), rows, {stem: origin[stem] for stem in rows})

    def prop_crush(self):
        pairs = []
        for path in self._props("ebps/environment/"):
            table = self.retail.table(path)
            if get(table, "impass_ext") is not None:
                health = get(table, "health_ext")
                hitpoints = 0.0 if get(health, "is_invincible") is True else get(health, "hitpoints") or 0.0
                pairs.append((stem_of(path), (self._crush(table), hitpoints, get(health, "armor") or 0.0), path))
        return Derived(("crush tier", "hitpoints", "armor"), *self._rows(pairs))

    def _simbox(self, table):
        box = get(table, "entity_blueprint_ext", "simbox")
        scale, offset = get(box, "scale"), get(box, "offset")
        return tuple(get(scale, axis) or 0.0 for axis in "xyz") + (get(offset, "x") or 0.0, get(offset, "z") or 0.0)

    def wall_props(self):
        pairs = []
        for path in self._props("ebps/environment/", "ebps/gameplay/"):
            table = self.retail.table(path)
            vault = get(table, "vaultable_ext") is not None
            if (vault or get(table, "wall_ext") is not None) and get(table, "impass_ext", "land") is True:
                x, y, z, _, _ = self._simbox(table)
                pairs.append((stem_of(path), (x, z, y, vault), path))
        return Derived(("half length", "half depth", "half height", "vaultable"), *self._rows(pairs))

    def vehicle_props(self):
        pairs = []
        for path in self._props("ebps/environment/"):
            if "/objects/vehicles/" not in path:
                continue
            table = self.retail.table(path)
            x, _, z, _, _ = self._simbox(table)
            level = self.COVER_LEVEL.get(get(table, "obj_cover_ext", "cover_type"), 0)
            pairs.append((stem_of(path), (get(table, "health_ext", "hitpoints") or 0.0, level, z, x), path))
        return Derived(("hp", "cover_level", "simbox z", "simbox x"), *self._rows(pairs))

    def boxes(self):
        pairs = []
        for path in self._props("ebps/environment/", "ebps/gameplay/"):
            x, y, z, ox, oz = self._simbox(self.retail.table(path))
            pairs.append((stem_of(path), (x, z, ox, oz, y), path))
        return Derived(("half x", "half z", "offset x", "offset z", "half height"), *self._rows(pairs))

    def solid_props(self):
        pairs = []
        for path in self._props("ebps/environment/", "ebps/gameplay/"):
            table = self.retail.table(path)
            x, y, z, ox, oz = self._simbox(table)
            pairs.append((stem_of(path), (x, z, ox, oz, y, self._crush(table)), path))
        return Derived(("half x", "half z", "offset x", "offset z", "half height", "crush tier"), *self._rows(pairs))

    def sight_blockers(self):
        pairs = []
        for path in self._props("ebps/environment/", "ebps/gameplay/"):
            table = self.retail.table(path)
            sight = get(table, "line_of_sight_ext")
            blocks = get(sight, "does_block_line_of_sight")
            if blocks in (None, "Never") or get(table, "hold_ext") is not None or "smoke" in path:
                continue
            x, _, z, ox, oz = self._simbox(table)
            if get(sight, "use_blocking_box") is True:
                box = get(sight, "blocking_box")
                x, z = get(box, "x") or x, get(box, "z") or z
            pairs.append((stem_of(path), (x, z, ox, oz), path))
        return Derived(("half x", "half z", "offset x", "offset z"), *self._rows(pairs))

    def houses_seen_through(self):
        pairs = [(stem_of(path), (), path) for path in self._props("ebps/environment/", "ebps/gameplay/")
                 if get(self.retail.table(path), "hold_ext") is not None
                 and get(self.retail.table(path), "line_of_sight_ext", "does_block_line_of_sight") in (None, "Never")]
        return Derived((), *self._rows(pairs))

    def map_holds(self):
        pairs = []
        for path in self._props("ebps/environment/", "ebps/gameplay/tactical_objectives"):
            hold = get(self.retail.table(path), "hold_ext")
            if hold is not None:
                pairs.append((stem_of(path), (get(hold, "num_slots") or 0, get(hold, "num_squad_slots") or 0), path))
        return Derived(("num_slots", "num_squad_slots"), *self._rows(pairs))

    def no_hold(self):
        pairs = [(stem_of(path), (), path) for path in self._props("ebps/environment/", "ebps/gameplay/")
                 if get(self.retail.table(path), "hold_ext") is None]
        return Derived((), *self._rows(pairs))

    def building_fire(self):
        usual = (480.0, 180.0)
        pairs = []
        for path in self._props("ebps/environment/"):
            fire = get(self.retail.table(path), "building_destruction_ext", "fire")
            values = (get(fire, "ignition_threshold"), get(fire, "smoking_threshold"))
            if None not in values and not (same(values[0], usual[0]) and same(values[1], usual[1])):
                pairs.append((stem_of(path), values, path))
        return Derived(("ignition_threshold", "smoking_threshold"), *self._rows(pairs))

    def bridges(self):
        pairs = []
        for path in self._props("ebps/environment/", "ebps/gameplay/"):
            table = self.retail.table(path)
            x, _, z, _, _ = self._simbox(table)
            pairs.append((stem_of(path), (min(x, z), max(x, z), get(table, "health_ext", "hitpoints") or 0.0), path))
        return Derived(("half width", "half length", "hitpoints"), *self._rows(pairs))

    # -- squad tables --------------------------------------------------------------

    def _per_squad(self, columns, read):
        pairs = []
        for path in self.retail.paths("sbps/"):
            values = read(path, self.retail.table(path))
            if values is not None:
                pairs.append((stem_of(path), values, path))
        return Derived(columns, *self._rows(pairs))

    def withdraw_only(self):
        def read(path, table):
            keep = get(table, "squad_retreat_ext", "withdraw_only") is True and not self.is_vehicle(path)
            return () if keep and "/aircraft" not in path and "team_weapon" in self._unit_types(path) else None
        return self._per_squad((), read)

    def _unit_types(self, squad_path):
        out = set()
        for path, _ in self.loadout(squad_path):
            out.update(v for _, v in walk(get(self.retail.table(path), "type_ext", "unit_type_list") or ()) if v)
        return out

    def camouflage(self):
        def read(path, _table):
            for entity, _ in self.loadout(path):
                ext = get(self.retail.table(entity), "camouflage_ext")
                if ext is not None and get(ext, "camouflage_type"):
                    return tuple(get(ext, key) or 0.0 for key in columns)
            return None
        columns = ("revert_time", "revert_multiplier", "revert_max", "combat_reset_time", "detection_radius")
        return self._per_squad(columns, read)

    def camo_detection(self):
        def read(path, _table):
            units = self.loadout(path)
            radius = units and get(self.retail.table(units[0][0]), "sight_ext", "detect_camouflage", "tp_global")
            return (radius,) if radius and radius > 10.0 else None
        return self._per_squad(("detect radius",), read)

    def pop_build(self):
        def read(path, table):
            pop = seconds = 0.0
            pops = get(table, "squad_population_ext") or ()
            pop += sum(v for _, v in walk(pops) if isinstance(v, float))
            for entity, count in self.loadout(path):
                record = self.retail.table(entity)
                own = get(record, "population_ext") or ()
                pop += count * sum(v for _, v in walk(own) if isinstance(v, float))
                seconds += count * (get(record, "cost_ext", "time_cost", "time_seconds") or 0.0)
            return (round(pop), seconds)
        return self._per_squad(("population", "build seconds"), read)

    def transport_holds(self):
        def read(path, _table):
            if not self.is_vehicle(path):
                return None
            hold = get(self.retail.table(self.hull(path)), "hold_ext")
            if hold is None or not get(hold, "num_squad_slots"):
                return None
            kinds = {v for _, v in walk(get(hold, "acceptable_types") or ())}
            return (get(hold, "num_slots") or 0, get(hold, "num_squad_slots") or 0,
                    "hold_heavy_machine_gun" in kinds, "hold_mortar" in kinds)
        return self._per_squad(("model_slots", "squad_slots", "machine_guns", "mortars"), read)

    def reinforce_radius(self):
        def read(path, _table):
            hull = self.hull(path)
            if not hull:
                return None
            radius = get(self.retail.table(hull), "spawner_ext", "reinforce_radius")
            return (radius or 0.0,) if self.is_vehicle(path) else None
        return self._per_squad(("reinforce_radius",), read)

    def primary_range(self):
        """The reach of any gun the hull carries: which one is the main gun is POZ2's reading."""
        def read(path, _table):
            reach = {get(self.retail.table(weapon), "weapon_bag", "range", "max")
                     for weapon in self.hull_weapons(path)} - {None}
            return (AnyOf(sorted(reach)),) if reach else None
        return self._per_squad(("range/max",), read)

    def hull_weapons(self, squad_path):
        """Weapons the hull is built with, and those its upgrades can fit."""
        hull = self.hull(squad_path)
        if not hull:
            return []
        out = [target for target in self.graph.edges(hull) if target.startswith("weapon/")]
        for source in (hull, squad_path):
            for upgrade in self.graph.edges(source):
                if upgrade.startswith("upgrade/"):
                    for target in self.graph.edges(upgrade):
                        if target.startswith("slot_item/"):
                            out.extend(t for t in self.graph.edges(target) if t.startswith("weapon/"))
                        elif target.startswith("weapon/"):
                            out.append(target)
        return out

    CRUSH_MODE = {"crush_light": "Light", "crush_medium": "Medium", "crush_heavy": "Heavy"}

    def vehicle_crush(self):
        """What the first entity of a squad with a `crush_ext` does by driving."""
        def read(path, _table):
            for entity, _ in self.loadout(path):
                table = self.retail.table(entity)
                crush = get(table, "crush_ext")
                if crush is not None and get(table, "flight_ext") is None and entity.startswith("ebps/races/"):
                    mode = self.CRUSH_MODE.get(get(crush, "default_crush_mode"), "None")
                    return mode, get(crush, "ice_damage") or 0.0, get(crush, "crushes_humans") is True
            return None
        return self._per_squad(("default_crush_mode", "ice_damage", "crushes_humans"), read)

    # -- weapons, items, upgrades ------------------------------------------------------

    def vehicle_weapons(self):
        """Every weapon a playable vehicle can mount, by hull or by upgrade."""
        out = {}
        for path in self.squads():
            if not self.is_vehicle(path):
                continue
            hull = self.hull(path)
            for target in self.graph.edges(hull):
                if target.startswith("weapon/"):
                    out.setdefault(target, path)
        return out

    def gun_arcs(self):
        pairs = []
        for path in self.retail.paths("weapon/"):
            tracking = get(self.retail.table(path), "weapon_bag", "tracking")
            left, right = get(tracking, "normal", "max_left"), get(tracking, "normal", "max_right")
            if left is not None and right is not None:
                pairs.append((stem_of(path), (abs(left), abs(right), get(tracking, "fire_cone_angle") or 0.0), path))
        return Derived(("max_left", "max_right", "fire_cone_angle"), *self._rows(pairs))

    def drop_rates(self):
        """One weapon can sit in several items: every rate it has is acceptable."""
        rates, origin = {}, {}
        for path in self.retail.paths("slot_item/"):
            if "/sp/" in path:
                continue
            bag = get(self.retail.table(path), "slot_item_bag")
            weapon = stem_of(get(bag, "weapon", "weapon"))
            rate = get(bag, "drop_rate") or 0.0
            if weapon and rate > 0:
                rates.setdefault(weapon, []).append(rate)
                origin.setdefault(weapon, path)
        return Derived(("drop_rate",), {k: (AnyOf(v),) for k, v in rates.items()}, origin)

    def slot_sizes(self):
        """The weapon slots of each gun that can fall, from the items that let it."""
        sizes, origin = {}, {}
        for path in self.retail.paths("slot_item/"):
            if "/sp/" in path:
                continue
            bag = get(self.retail.table(path), "slot_item_bag")
            weapon = stem_of(get(bag, "weapon", "weapon"))
            if weapon and (get(bag, "drop_rate") or 0.0) > 0:
                sizes.setdefault(weapon, []).append(get(bag, "slot_size") or 0.0)
                origin.setdefault(weapon, path)
        return Derived(("slot_size",), {k: (AnyOf(v),) for k, v in sizes.items()}, origin)

    def supply_upgrades(self):
        pairs = []
        for path in self.graph.reachable("upgrade"):
            bag = get(self.retail.table(path), "upgrade_bag")
            for _, ref, block in refs(get(bag, "requirements") or ()):
                if ref.endswith("required_in_territory.lua") and get(block, "in_supply") is True:
                    pairs.append((stem_of(path), (), path))
                    break
        return Derived((), *self._rows(pairs))

    def wrecks(self):
        pairs = []
        for path in self.retail.paths("ebps/races/"):
            table = self.retail.table(path)
            wreck = get(table, "health_ext", "wreck_entity")
            target = self.retail.resolve("ebps", wreck) if "/vehicles/" in path else None
            if target:
                hull = self.retail.table(target[0])
                cost = get(hull, "cost_ext", "time_cost")
                hp = get(hull, "health_ext", "hitpoints")
                pairs.append((stem_of(path), (stem_of(wreck), get(cost, "cost", "fuel") or 0.0,
                                              get(cost, "cost", "munition") or 0.0,
                                              get(cost, "time_seconds") or 0.0, hp or 0.0), path))
        return Derived(("wreck", "fuel", "munitions", "time_seconds", "hitpoints"), *self._rows(pairs))

    def ability_recharge(self):
        pairs = [(stem_of(path), (get(self.retail.table(path), "ability_bag", "recharge_time") or 0.0,), path)
                 for path in self.retail.paths("abilities/")]
        return Derived(("recharge_time",), *self._rows(pairs))

    def weapon_exists(self):
        return Derived((), *self._rows((stem_of(p), (), p) for p in self.retail.paths("weapon/")))

    def ability_exists(self):
        return Derived((), *self._rows((stem_of(p), (), p) for p in self.retail.paths("abilities/")))

    def at_snares(self):
        pairs = []
        for path in self.retail.paths("abilities/"):
            bag = get(self.retail.table(path), "ability_bag")
            pairs.append((stem_of(path), (get(bag, "range") or 0.0, get(bag, "cost", "munition") or 0.0,
                                          get(bag, "recharge_time") or 0.0), path))
        return Derived(("range", "cost_mun", "recharge_secs"), *self._rows(pairs))

    # -- text and icons ------------------------------------------------------------------

    def _text(self, value):
        return " ".join((self.retail.text(value) or "").split())

    def roster(self):
        def read(path, _table):
            manpower = fuel = 0.0
            for entity, count in self.loadout(path):
                cost = get(self.retail.table(entity), "cost_ext", "time_cost", "cost")
                manpower += count * (get(cost, "manpower") or 0.0)
                fuel += count * (get(cost, "fuel") or 0.0)
            return ("attrib/" + path, round(manpower), round(fuel))
        return self._per_squad(("sbps_path", "manpower", "fuel"), read)

    def squad_icons(self):
        def read(path, _table):
            infos = [get(block, "info") for block in
                     children(get(self.retail.table(path), "squad_ui_ext", "race_list"))]
            return tuple(AnyOf(sorted({get(info, key) or "" for info in infos}))
                         for key in ("icon_name", "portrait_name_summer", "symbol_icon_name"))
        return self._per_squad(("icon", "portrait", "symbol"), read)

    def squad_assets(self):
        base = self.squad_icons()
        rows = {}
        for key, icons in base.rows.items():
            path = base.origin[key]
            names = {self._text(get(get(block, "info"), "screen_name"))
                     for block in children(get(self.retail.table(path), "squad_ui_ext", "race_list"))}
            rows[key] = (AnyOf(sorted(names)),) + icons
        return Derived(("name", "icon", "portrait", "symbol"), rows, base.origin)

    def commanders(self):
        pairs = []
        for path in self.retail.paths("commander/"):
            bag = get(self.retail.table(path), "commander_bag")
            name = self._text(get(bag, "name"))
            if "/pm/" in path or not name or not children(get(bag, "commander_abilities"), "commander_ability"):
                continue  # an empty placeholder
            pairs.append(("attrib/" + path, (get(bag, "server_item", "server_id") or 0, name), path))
        return Derived(("server_id", "name"), *self._rows(pairs))

    def bulletins(self):
        pairs = []
        for path in self.retail.paths("intel_bulletin/"):
            if "campaign" in path or "/tow" in path:
                continue
            bag = get(self.retail.table(path), "intel_bag")
            pairs.append(("attrib/" + path, (get(bag, "server_item", "server_id") or 0, self._text(get(bag, "name")),
                                             AnyOf(self._text(get(bag, key)) for key in
                                                   ("description", "description_short"))), path))
        return Derived(("server_id", "name", "text"), *self._rows(pairs))

    def doctrine_abilities(self):
        pairs = []
        for path in self.retail.paths("commander_ability/"):
            bag = get(self.retail.table(path), "commander_ability_bag")
            pairs.append(("attrib/" + path, (self._text(get(bag, "name")), get(bag, "icon") or ""), path))
        return Derived(("name", "icon"), *self._rows(pairs))


class AnyOf(tuple):
    """Several retail values, any of which matches."""

    def __new__(cls, values):
        return super().__new__(cls, values)


def matches(poz2, retail):
    if isinstance(retail, AnyOf):
        return any(matches(poz2, value) for value in retail)
    if isinstance(poz2, str) and isinstance(retail, str):
        return " ".join(str(leaf(poz2)).split()) == retail
    return same(poz2, retail)


def _is_empty(values):
    """A row that says "none" and a row that is not there mean the same."""
    return bool(values) and all(value in (0, 0.0, False, "") for value in values)


def _named(item, source, crate):
    """A call to a `const fn` that only builds a struct, as that struct."""
    if not isinstance(item, Call):
        return item
    _, body = source.function(item.name.rsplit("::", 1)[-1], crate)
    names = re.findall(r"^\s*(\w+)\s*(?::\s*([^,\n]+))?,\s*$", body, re.M)
    given = iter(item)
    out = {}
    for name, literal in names:
        if literal:
            try:
                out[name] = float(literal)
            except ValueError:
                return item
        else:
            out[name] = next(given, None)
    return out or item


def table_rows(value, key=0, columns=None, unfold=lambda item: item):
    """POZ2 table to key -> values. `columns` picks the values to compare, by index or name."""
    rows = {}
    for row in value:
        if isinstance(row, str):
            rows[str(row).lower()] = ()
            continue
        picked = []
        for column in columns or ():
            item = row
            for step in str(column).split("."):
                if not step.isdigit():
                    item = unfold(item)
                item = item[step] if isinstance(item, dict) else item[int(step)]
            picked.append(item)
        rows[str(row[key]).lower()] = tuple(picked)
    return rows


def check_table(rule, source, deriver):
    graph_level = deriver.graph.level
    name, crate = rule["name"], rule["crate"]
    site = source.const_site(name, crate)
    empty = dict(name=name, crate=crate, site=site, rule=rule, table_rows=0, retail_rows=0,
                 stale=[], missing=[], extra=[], origin={}, columns=())
    if site is None:
        return Result(**empty, error="the table is gone from the source")
    value = source.const(name, crate=crate)
    if not isinstance(value, list):
        return Result(**empty, error="the table could not be read")
    try:
        ours = table_rows(value, rule.get("key", 0), rule.get("columns"),
                          lambda item: _named(item, source, crate))
    except (KeyError, IndexError, TypeError, ValueError) as error:
        return Result(**empty, error=f"the row shape changed ({type(error).__name__})")
    derived = getattr(deriver, rule["derive"])()
    theirs = {key.lower(): values for key, values in derived.rows.items()}
    origin = {key.lower(): path for key, path in derived.origin.items()}
    stale = []
    for key in sorted(set(ours) & set(theirs)):
        wrong = [(derived.columns[i], a, b) for i, (a, b) in enumerate(zip(ours[key], theirs[key]))
                 if not matches(a, b)]
        if wrong:
            stale.append((key, wrong))
    # A blueprint outside the folders a derivation covers is still a blueprint.
    extra = sorted(key for key in set(ours) - set(theirs)
                   if not _is_empty(ours[key]) and not deriver.retail.resolve("ebps", key))
    missing = sorted(key for key in set(theirs) - set(ours)
                     if not _is_empty(theirs[key]) and not deriver.optional(origin[key])
                     and graph_level(origin[key]) in IN_PLAY) if rule.get("coverage", "full") == "full" else []
    return Result(name, crate, site, rule, len(ours), len(theirs), stale, missing, extra, origin,
                  derived.columns, None)


def check_all(source, retail, graph):
    deriver = Deriver(retail, graph)
    rules = load_rules("tables.toml")
    return [check_table(rule, source, deriver) for rule in rules["table"]], rules


def weight_of(result, graph, keys):
    """Exposure-weighted count and best exposure level of some rows."""
    levels = [graph.level(result.origin.get(key, "")) for key in keys]
    best = max(levels, key=EXPOSURE_WEIGHT.get, default="unreachable")
    return sum(EXPOSURE_WEIGHT[level] for level in levels), best


__all__ = ["check_all", "weight_of", "Deriver", "required_upgrades"]
