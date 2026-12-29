"""Which retail blueprints a multiplayer match can touch, and how prominent each is.

The walk starts from the five army files, the commander files, the tuning file and
the map props, and follows blueprint references by the field that holds them.
References inside requirement trees name a condition and do not put the blueprint
into play, so the walk stops there. A building does not bring a squad into play when the
squad's own requirements ask for an upgrade no match can hold (campaign and Theater of War
unlocks); an ability that sends the same squad does.
"""

from retail_model import children, get, stem_of, walk

EXPOSURE_WEIGHT = {
    "core_roster": 1.0,
    "commander_unit": 0.7,
    "map_prop": 0.5,
    "mp_other": 0.3,
    "unreachable": 0.0,
}
EXPOSURE_ORDER = tuple(EXPOSURE_WEIGHT)
RACES = ("soviet", "german", "aef", "west_german", "british")

# Field name -> archive folder its value names a blueprint in.
REFERENCE_FIELDS = {
    "abilities": ("ability", "ability_to_add", "unlocked_ability", "self_destruct_ability",
                  "dispatch_ability", "counter_with_ability"),
    "upgrade": ("upgrade", "upgrade_pbg", "upgrade_name", "upgrade_to_remove", "archetype_upgrade",
                "reward_upgrade"),
    "weapon": ("weapon", "weapon_name", "weapon_to_override", "crash_weapon_name", "dot_weapon",
               "detonation_weapon_name", "ram_target_weapon", "ram_self_weapon"),
    "slot_item": ("slot_item", "accessory_weapon_item"),
    "aura": ("aura",),
    "critical": ("critical", "critical_name"),
    "commander_ability": ("commander_ability",),
    "construction_menu": ("construction_menu",),
    "sbps": ("squad", "squad_blueprint", "aircraft_squad_name", "rebuilt_squad", "squad_name",
             "capture_squad_blueprint", "driver_squad_blueprint", "on_construction_squad",
             "squad_in_hold", "squad_to_spawn", "replacement_squad_type"),
    "ebps": ("projectile", "entity_blueprint", "entity_blueprint_name", "building", "ebp",
             "entity_types_to_choose", "wreck_entity", "rebuilt_entity", "entity_to_spawn",
             "drop_item_entity", "entity_pbg", "base_building", "unlocked_building", "brewup",
             "replace_entity", "border_entity", "demo_entity", "engineer_to_spawn", "entity",
             "entity_type_to_retreat_to", "aircraft_name"),
}
FIELD_KIND = {field: kind for kind, fields in REFERENCE_FIELDS.items() for field in fields}
NUMBERED_LISTS = {"healing_auras": "aura", "heat_auras": "aura", "player_upgrades": "upgrade"}
# A list of squads that gain something is not a list of squads that spawn.
SKIP_PARTS = {"upgraded_squads", "unit_type_list", "repair_station_ext"}


def references(table):
    """(kind, name) for each blueprint a record puts into play."""
    for path, value in walk(_without_removals(table)):
        if not isinstance(value, str) or not value:
            continue
        if any(part.startswith("requirement") or part in SKIP_PARTS for part in path):
            continue
        leaf = path[-1]
        kind = FIELD_KIND.get(leaf)
        if kind is None and len(path) > 1:
            kind = NUMBERED_LISTS.get(path[-2])
            if leaf == "type" and "unit_list" in path:
                kind = "ebps"
        if kind:
            yield kind, value


def _without_removals(table):
    """A record without the actions that take something away."""
    ref = get(table, "$REF")
    if isinstance(ref, str) and ref.lower().endswith(("slot_item_remove.lua", "upgrade_remove.lua")):
        return ()
    return tuple((key, _without_removals(value) if isinstance(value, tuple) else value) for key, value in table or ())


def must_have(block):
    """Upgrades that every way of meeting a requirement table needs."""
    needed = set()
    for value in children(block):
        ref = get(value, "$REF")
        if not isinstance(ref, str):
            continue
        name = ref.lower().replace("/", "\\").rsplit("\\", 1)[-1]
        if name in ("required_player_upgrade.lua", "required_squad_upgrade.lua", "required_entity_upgrade.lua"):
            if get(value, "is_present") is not False and get(value, "upgrade_name"):
                needed.add(get(value, "upgrade_name"))
        elif name == "required_all_in_list.lua":
            needed |= must_have(get(value, "requirements"))
        elif name == "required_any_in_list.lua":
            ways = [must_have((("requirement", way),)) for way in children(get(value, "requirements"))]
            needed |= set.intersection(*ways) if ways else set()
    return needed


def required_upgrades(table):
    """Upgrade names a record's requirement trees ask for."""
    for path, value in walk(table):
        if path[-1] == "upgrade_name" and any(part.startswith("requirement") for part in path):
            if isinstance(value, str) and value:
                yield value


class Graph:
    """Exposure and race of every reachable record."""

    def __init__(self, retail):
        self.retail = retail
        self._edges = {}
        self._built = set()  # (building, squad it trains)
        self.dangling = {}
        self.locked = {}  # squad -> upgrades no match can hold
        while True:
            self.exposure, self.races, self.parent = {}, {}, {}
            self._build()
            found = self._locked_squads()
            if not found:
                break
            self.locked.update(found)
        self._keep_leftovers()

    # -- queries ------------------------------------------------------------

    def level(self, path):
        return self.exposure.get(path, "unreachable")

    def weight(self, path):
        return EXPOSURE_WEIGHT[self.level(path)]

    def reachable(self, category=None, playable=False):
        """Reachable paths of a category. `playable` leaves out props and leftovers."""
        cat = self.retail.category
        return [
            path
            for path in sorted(self.exposure)
            if (category is None or cat[path] == category)
            and (not playable or self.exposure[path] in ("core_roster", "commander_unit"))
        ]

    def race(self, path):
        return sorted(self.races.get(path, ()))

    def why(self, path):
        """The chain of references that puts a record into play."""
        chain = [path]
        while path in self.parent and self.parent[path] and self.parent[path] not in chain:
            path = self.parent[path]
            chain.append(path)
        return chain

    def edges(self, path):
        found = self._edges.get(path)
        if found is None:
            found = []
            table = self.retail.table(path)
            built = {name for where, name in walk(get(table, "spawner_ext", "spawn_items") or ()) if where[-1] == "squad"}
            for kind, name in references(table):
                targets = self.retail.resolve(kind, name)
                if targets:
                    found.append(self._closest(path, targets))
                    if kind == "sbps" and name in built:
                        self._built.add((path, found[-1]))
                else:
                    self.dangling.setdefault((kind, stem_of(name)), path)
            found = self._edges[path] = list(dict.fromkeys(found))
        return found

    @staticmethod
    def _closest(path, targets):
        """Several folders can hold one stem: take the one nearest the referrer."""
        if len(targets) == 1:
            return targets[0]
        parts = path.split("/")[1:]

        def shared(target):
            return len(set(parts) & set(target.split("/")[1:-1]))

        return max(targets, key=lambda target: (shared(target), target))

    # -- building -----------------------------------------------------------

    def _locked_squads(self):
        found = {}
        for path in self.exposure:
            if not path.startswith("sbps/") or path in self.locked:
                continue
            missing = [name for name in must_have(get(self.retail.table(path), "squad_requirement_ext", "requirement_table"))
                       if not any(target in self.exposure for target in self.retail.resolve("upgrade", name))]
            if missing:
                found[path] = sorted(map(stem_of, missing))
        return found

    def _has_multiplayer_twin(self, kind, name):
        stem = stem_of(name)
        return not stem.endswith("_mp") and bool(self.retail.resolve(kind, stem + "_mp"))

    def _spread(self, roots, level, race):
        """Breadth-first from the roots. A stronger level already set is kept."""
        queue = [(root, None) for root in roots]
        seen = set()
        while queue:
            path, parent = queue.pop(0)
            if path in seen or (path in self.locked and (parent, path) in self._built):
                continue
            seen.add(path)
            if level != "map_prop" and parent and path.startswith("ebps/environment/"):
                # A wreck or a built sandbag is scenery whoever left it there.
                if path not in self.exposure:
                    self.exposure[path] = "map_prop"
                    self.parent[path] = parent
                continue
            held = self.exposure.get(path)
            if held is None or EXPOSURE_WEIGHT[level] > EXPOSURE_WEIGHT[held]:
                self.exposure[path] = level
                self.parent[path] = parent
            if race:
                self.races.setdefault(path, set()).add(race)
            queue.extend((target, path) for target in self.edges(path) if target not in seen)

    def _army_roots(self, race):
        retail = self.retail
        bag = get(retail.table(f"army/{race}.rgd"), "army_bag") or ()
        names = [("ebps", v) for v in children(get(bag, "ai_production_info", "base_building_list"))]
        starts = get(bag, "starting_buildings") or ()
        for start in children(starts):
            key = get(start, "key") or ""
            if key.endswith("_mp") or key in ("bunker", "default"):
                names.extend(references(start))
        names.extend(references(get(bag, "start_actions") or ()))
        core = [self._closest(f"x/races/{race}/x", found)
                for kind, name in names
                if not self._has_multiplayer_twin(kind, name) and (found := retail.resolve(kind, name))]
        shared = [found[0] for name in children(get(bag, "abilities"), "ability")
                  if (found := retail.resolve("abilities", name))]
        return core, shared

    def _build(self):
        retail = self.retail
        shared = {}
        for race in RACES:
            for path in (f"army/{race}.rgd", f"racebps/{race}.rgd"):
                self.exposure[path] = "core_roster"
                self.races[path] = {race}
                self.parent[path] = None
            core, shared[race] = self._army_roots(race)
            self._spread(core, "core_roster", race)
        for path in retail.paths("commander/"):
            if "_tow_" in path:
                continue  # Theater of War missions only
            table = retail.table(path)
            races = [value for value in children(
                get(table, "commander_bag", "server_item", "races"), "race") if value in RACES]
            race = races[0] if races else next((r for r in RACES if f"/{r}/" in path), None)
            self._spread([path], "commander_unit", race)
        # An army registers every commander ability it may ever hold, and each one asks
        # for the upgrade its commander grants. Whatever no commander claims is left over.
        for race in RACES:
            for path in shared[race]:
                gates = [target for name in required_upgrades(retail.table(path))
                         for target in retail.resolve("upgrade", name)]
                held = [gate for gate in gates if self.exposure.get(gate) == "commander_unit"]
                if held:
                    self._spread([path], "commander_unit", race)
                    self.parent[path] = self.parent[path] or held[0]
                elif all(self.exposure.get(gate) == "core_roster" for gate in gates):
                    # Gated by the army's own buildings, or by nothing: the King Tiger.
                    self._spread([path], "core_roster", race)
        for race in RACES:
            self._spread([p for p in shared[race] if p not in self.exposure], "mp_other", race)
        for path in retail.paths("intel_bulletin/"):
            if "campaign" not in path and "/tow" not in path:
                self._spread([path], "mp_other", None)
        for path in retail.paths("tuning/"):
            self.exposure[path] = "core_roster"
            self.parent[path] = None
            self._spread(self.edges(path), "mp_other", None)
        props = [path for path in retail.paths("ebps/")
                 if retail.category[path] in ("ebps_props", "ebps_gameplay")
                 and not path.startswith(("ebps/projectile/", "ebps/cinematics/", "ebps/props/pm/",
                                          "ebps/races/", "ebps/gameplay/campaign/",
                                          "ebps/gameplay/pm/"))]
        for path in props:
            if path not in self.exposure:
                self.exposure[path] = "map_prop"
                self.parent[path] = None
        for path in props:
            for target in self.edges(path):
                if target not in self.exposure:
                    self._spread([target], "map_prop" if target.startswith("ebps/environment/")
                                 else "mp_other", None)

    def _keep_leftovers(self):
        """Multiplayer files no reference reached still ship with the game. They stay at the
        lowest weight, so that a hole in the walk cannot hide a field."""
        retail = self.retail
        self.orphans = set()
        for path in retail.paths():
            if path in self.exposure or retail.category[path] not in (
                    "sbps", "ebps_races", "weapon", "abilities", "upgrade", "slot_item"):
                continue
            if stem_of(path).endswith("_mp") and "/pm/" not in path:
                self.exposure[path] = "mp_other"
                self.parent[path] = None
                self.orphans.add(path)
