"""The four kinds of check. Each returns findings; report.py ranks and writes them.

1. coverage     fields that vary between reachable blueprints and that nothing reads
2. structure    shapes POZ2 flattens, drops or decides by name
3. tables       embedded RETAIL_* tables against the archive
4. interpreters action, requirement and modifier types that no code names

A finding holds retail values. It must only ever be written outside the repository.
"""

import re
from collections import Counter, defaultdict
from fnmatch import fnmatchcase

import tables as tablecheck
from graph import EXPOSURE_ORDER, EXPOSURE_WEIGHT
from ledger import BLOCKS, READ, load_rules
from poz2_source import REPO, Call, Name, decide, tokens
from retail_model import children, get, number, refs, stem_of, walk


class Context:
    """Everything the checks read, built once."""

    def __init__(self, retail, graph, source, fields, entries, readers):
        self.retail = retail
        self.graph = graph
        self.source = source
        self.fields = fields
        self.entries = entries
        self.readers = readers
        rules = load_rules("clusters.toml")
        self.clusters = rules["cluster"]
        self.severity = rules["severity"]
        self.confidence = rules["confidence"]
        self.structure = load_rules("structure.toml")
        self.derive = tablecheck.Deriver(retail, graph)
        self.findings = []
        self.notes = []
        self.ids = Counter()

    def add(self, kind, key, cluster, statement, retail, poz2, paths=(), affected=None, reach=None,
            count=None, exposure=None, confidence="exact", severity=None, fix_class=None):
        """Record one finding. `paths` are archive records and set the exposure."""
        spec = self.clusters[cluster]
        severity = severity or spec["severity"]
        paths = list(paths)
        levels = [self.graph.level(path) for path in paths]
        if exposure is None:
            exposure = max(levels, key=EXPOSURE_WEIGHT.get, default="mp_other")
        names = affected if affected is not None else sorted({stem_of(path) for path in paths})
        weight = reach if reach is not None else sum(EXPOSURE_WEIGHT[level] for level in levels)
        slug = re.sub(r"[^a-z0-9]+", "-", key.lower()).strip("-")
        ident = f"L1-{kind.upper()}-{slug}"
        self.ids[ident] += 1
        if self.ids[ident] > 1:
            ident = f"{ident}-{self.ids[ident]}"
        score = EXPOSURE_WEIGHT[exposure] * self.severity[severity] * self.confidence[confidence]
        self.findings.append({
            "id": ident,
            "class": kind,
            "cluster": cluster,
            "fix_class": fix_class or spec["fix_class"],
            "exposure": exposure,
            "severity": severity,
            "confidence": self.confidence[confidence],
            "score": round(score, 4),
            "reach": round(weight, 1),
            "affected_count": count if count is not None else len(names),
            "affected": list(names),
            "statement": statement,
            "retail": retail,
            "poz2": poz2,
            "evidence_cmd": f"python3 tools/parity-engine/parity_audit.py explain {ident}",
        })

    def covered(self, check):
        """Names another part of POZ2 already takes care of, by the rules in structure.toml."""
        names = set()
        for rule in self.structure["covered"]:
            if rule["check"] == check:
                if self.source.mentions(rule["symbol"]):
                    names.update(rule["names"])
                else:
                    self.missing_symbol(f"cover for {check}", rule["symbol"])
        return names

    def missing_symbol(self, what, name):
        self.notes.append(f"{what}: `{name}` is no longer in the source; update parity/rules/structure.toml")


def plural(count, one, many=None):
    return f"{count} {one if count == 1 else many or one + 's'}"


def verb(count, one, many):
    return one if count == 1 else many


def spread(field):
    """A short account of the values one field takes."""
    values = [value for value in field.values if not isinstance(value, bool)]
    numbers = [value for value in values if isinstance(value, (int, float))]
    if numbers and len(numbers) == len(values):
        if len(numbers) == 1:
            return number(numbers[0])
        return f"{len(numbers)} values, {number(min(numbers))} to {number(max(numbers))}"
    common = ", ".join(str(value)[:40] or "(empty)" for value in field.common(4))
    more = f" and {field.distinct - 4} more" if field.distinct > 4 else ""
    return f"{common}{more}"


# ---------------------------------------------------------------------------
# 1. Coverage
# ---------------------------------------------------------------------------


def _group(path):
    parts = path.split("/")
    if path.startswith("@"):
        return "/".join(parts[:2])
    if parts[0] in ("weapon", "abilities", "upgrade", "slot_item", "army", "critical", "commander"):
        return "/".join(parts[:3]) if len(parts) > 3 else "/".join(parts[:2])
    if parts[0] == "tuning":
        return "/".join(parts[:2])
    if len(parts) > 3 and parts[2] in ("suppression", "criticals", "detect_camouflage", "race_list"):
        return "/".join(parts[:3])
    return "/".join(parts[:2])


def coverage(ctx):
    """Unread fields, grouped by the table that holds them, ranked by exposure and count."""
    groups = defaultdict(list)
    undecided = 0
    for path, entry in ctx.entries.items():
        field = ctx.fields.get(path)
        if field is None or entry["disposition"] in READ + ("ignored",):
            continue
        if entry["disposition"] == "undecided":
            undecided += 1
            continue
        if path.startswith("@") and entry["disposition"] == "unmodeled":
            continue  # counted, with its uses, by the interpreter census
        groups[(entry["cluster"], entry["disposition"], _group(path))].append((path, field))
    if undecided:
        ctx.notes.append(f"{undecided} fields in the ledger are undecided and in no root cause")
    everywhere = len(ctx.graph.reachable("sbps", playable=True))
    for (cluster, disposition, group), members in sorted(groups.items()):
        members.sort(key=lambda pair: (-pair[1].deviating * pair[1].weight / pair[1].files, pair[0]))
        # That an extension exists says less than a field whose value differs.
        valued = [pair for pair in members if not pair[0].endswith("/[present]")]
        top = (valued or members)[0][1]
        tuning = group.startswith("tuning/")
        fields = [{"path": path, "blueprints": field.files, "off_the_usual_value": field.deviating, "values": spread(field),
                   **({"compared_in": ctx.entries[path]["test"]} if "test" in ctx.entries[path] else {})}
                  for path, field in (valued + [pair for pair in members if pair not in valued])[:40]]
        noun = plural(len(valued), "field")
        if tuning:
            statement = (f"`{group.split('/', 1)[1]}` holds {noun} in the global tuning file, "
                         "which POZ2 never opens.")
        elif valued:
            statement = (f"Found no reader in POZ2 for {noun} under `{group}`. "
                         f"Up to {plural(top.deviating, 'reachable blueprint')} differ from the usual value.")
            copied = sum("test" in ctx.entries[path] for path, _ in valued)
            if copied:
                statement += (f" {copied} of them {verb(copied, 'is', 'are')} compared by a test, "
                              "so a copy may be typed into the code.")
        else:
            statement = f"{plural(top.files, 'reachable blueprint')} have `{group}` and nothing in POZ2 reads it."
        examples = top.examples()
        ctx.add("coverage", group + ("-looks" if disposition == "presentation" else ""), cluster, statement,
                {"file": next(iter(examples), ""), "path": group, "value": fields},
                {"site": None, "value": "no runtime code found that names these keys"},
                affected=sorted({stem_of(file) for file in examples}),
                count=everywhere if tuning else top.deviating,
                reach=everywhere if tuning else top.weight * top.deviating / top.files,
                exposure="core_roster" if tuning else top.exposure, confidence="unread" if valued else "suspect")


# ---------------------------------------------------------------------------
# 2. Structure
# ---------------------------------------------------------------------------

UPGRADE_LEAVES = ("required_entity_upgrade", "required_squad_upgrade", "required_player_upgrade")


def tree(block):
    """A requirement table as a nested tuple: ('all'|'any'|'not'|'has'|'other', ...)."""
    parts = []
    for value in children(block):
        ref = get(value, "$REF")
        if not isinstance(ref, str) or not ref.lower().startswith("requirements\\"):
            continue
        name = ref.lower().rsplit("\\", 1)[-1].removesuffix(".lua")
        if name == "required_not":
            parts.append(("not", tree(get(value, "requirement_table"))))
        elif name in ("required_any_in_list", "required_all_in_list"):
            parts.append(("any" if "any" in name else "all",) + tree(get(value, "requirements"))[1:])
        elif name in UPGRADE_LEAVES:
            node = ("has", stem_of(get(value, "upgrade_name")))
            parts.append(("not", ("all", node)) if get(value, "is_present") is False else node)
        else:
            parts.append(("other", name))
    return ("all",) + tuple(parts)


def holds(node, owned):
    """True, False or None (unknown) when exactly the upgrades in `owned` are known to be there."""
    kind = node[0]
    if kind == "has":
        return True if node[1] in owned else None
    if kind == "other":
        return None
    results = [holds(child, owned) for child in node[1:]]
    if kind == "not":
        return None if results[0] is None else not results[0]
    if kind == "all":
        return False if False in results else (None if None in results else True)
    if not results:
        return True
    return True if True in results else (None if None in results else False)


def words(node):
    kind = node[0]
    if kind == "has":
        return f"has {node[1]}"
    if kind == "other":
        return node[1].removeprefix("required_").replace("_", " ")
    inner = [words(child) for child in node[1:]]
    if kind == "not":
        return f"NOT ({inner[0]})"
    return (" OR " if kind == "any" else " AND ").join(
        f"({text})" if " OR " in text or " AND " in text else text for text in inner) or "always"


def upgrade_tree(ctx, stem):
    found = ctx.retail.resolve("upgrade", stem)
    return tree(get(ctx.retail.table(found[0]), "upgrade_bag", "requirements")) if found else ("all",)


def _enum_body(match):
    return match.string[match.end(): match.string.index("}", match.end())]


def exclusivity(ctx):
    for rule in ctx.structure["one_of"]:
        gates = list(ctx.source.find(rule["gate"], (rule["crate"],)))
        enum = list(ctx.source.find(rf"\benum\s+{rule['enum']}\b", (rule["crate"],)))
        if not enum:
            ctx.missing_symbol("one-of upgrade check", rule["enum"])
            continue
        if not gates:
            continue  # nothing refuses a second upgrade any more
        for holder in rule["holders"]:
            for path in ctx.retail.resolve("ebps", holder):
                upgrades = list(dict.fromkeys(
                    stem_of(value) for where, value in walk(get(ctx.retail.table(path), "upgrade_ext") or ())
                    if where[-1] == "upgrade" and value))
                trees = {stem: upgrade_tree(ctx, stem) for stem in upgrades}
                stack, exclude = [], []
                for i, a in enumerate(upgrades):
                    for b in upgrades[i + 1:]:
                        blocked = holds(trees[a], {b}) is False or holds(trees[b], {a}) is False
                        (exclude if blocked else stack).append((a, b))
                site, _ = enum[0]
                variants = rule["variants"]
                for name in variants.values():
                    if name not in _enum_body(enum[0][1]):
                        ctx.missing_symbol(f"{rule['enum']} variant", name)
                absent = sorted({stem for pair in stack for stem in pair if stem not in variants})
                stack = [pair for pair in stack if not set(pair) & set(absent)]
                value = {stem: words(node) for stem, node in trees.items()}
                if stack:
                    ctx.add(
                        "structure", f"upgrades-stack-{holder}", "upgrade-requirement-graphs",
                        f"On `{holder}` retail lets "
                        + "; ".join(f"`{a}` stand with `{b}`" for a, b in stack)
                        + f". POZ2 keeps one `{rule['enum']}` per structure, so the second is refused.",
                        {"file": path, "path": "upgrade_bag/requirements", "value": value,
                         "stackable": stack, "exclusive": exclude},
                        {"site": site, "value": f"enum {rule['enum']}: one of N", "gate": gates[0][0]},
                        paths=[path], affected=upgrades)
                for stem in absent:
                    ctx.add(
                        "structure", f"upgrade-not-offered-{holder}-{stem}", "upgrade-requirement-graphs",
                        f"Retail offers `{stem}` on `{holder}`, beside the others. POZ2 does not have it, and its one "
                        f"`{rule['enum']}` per structure leaves no room for it.",
                        {"file": path, "path": "upgrade_ext/standard_upgrades", "value": value, "exclusive": exclude},
                        {"site": site, "value": f"enum {rule['enum']}: one of N"},
                        paths=ctx.retail.resolve("upgrade", stem), affected=[stem])


def _simple(node):
    return node[0] in ("has", "other")


def _lost_shape(block):
    """Why two flat lists, met by any one owned upgrade, cannot say what this tree says."""
    node = tree(block)
    reasons = set()

    def look(part, negated):
        kind = part[0]
        if kind == "not":
            inner = part[1]
            while inner[0] in ("all", "any") and len(inner) == 2:
                inner = inner[1]
            if inner[0] == "all" and sum(child[0] == "has" for child in inner[1:]) > 1:
                reasons.add("forbids a combination")
            look(inner, True)
        elif kind == "any":
            if len(part) > 2 and any(not _simple(child) for child in part[1:]) and not negated:
                reasons.add("a choice between groups")
            for child in part[1:]:
                look(child, negated)
        elif kind == "all":
            for child in part[1:]:
                look(child, negated)
    look(node, False)
    # Several player upgrades asked for together: the judge accepts any one of them. Those
    # with a "display" reason are kept apart and all enforced.
    joint = {stem_of(get(value, "upgrade_name")) for value in children(block)
             if str(get(value, "$REF")).lower().endswith("required_player_upgrade.lua")
             and get(value, "is_present") is not False and "display" not in (get(value, "reason") or "")}
    if len(joint) > 1:
        reasons.add("needs several upgrades at once")
    return sorted(reasons)


def flattened_trees(ctx):
    rule = ctx.structure["flattener"]
    site, _ = ctx.source.function(rule["function"], rule["crate"])
    judge, _ = ctx.source.function(rule["judge"], rule["crate"])
    if not site or not judge:
        ctx.missing_symbol("requirement flattener", rule["function"] if not site else rule["judge"])
        return
    for kind, bag in (("upgrade", "upgrade_bag"), ("abilities", "ability_bag")):
        lost = {}
        total = 0
        for path in ctx.graph.reachable(kind, playable=True):
            block = get(ctx.retail.table(path), bag, "requirements")
            total += bool(block)
            why = _lost_shape(block)
            if why:
                lost[path] = {"why": why, "tree": words(tree(block))}
        if lost:
            count = Counter(why for row in lost.values() for why in row["why"])
            ctx.add("structure", f"flattened-requirements-{kind}", "upgrade-requirement-graphs",
                    f"{len(lost)} of {total} {'ability' if kind == 'abilities' else kind} requirement trees say more than "
                    "a list of needed names and a list of forbidden names can: "
                    + ", ".join(f"{why} ({n})" for why, n in count.most_common())
                    + f". `{rule['function']}` keeps only the two lists and `{rule['judge']}` accepts any one owned upgrade.",
                    {"file": next(iter(lost)), "path": f"{bag}/requirements",
                     "value": {stem_of(path): row for path, row in lost.items()}},
                    {"site": site, "value": f"two flat lists, judged at {judge}"}, paths=lost, confidence="suspect")


def directional(ctx):
    rule = ctx.structure["directional"]
    rows = ctx.source.const(rule["table"], crate=rule["crate"])
    if not isinstance(rows, list):
        ctx.missing_symbol("directional abilities", rule["table"])
        rows = []
    strikes = {str(row[0]).lower() for row in rows}
    everything, unaimed = [], defaultdict(list)
    kits = embedded_names(ctx)
    for path in ctx.retail.paths("abilities/"):
        bag = get(ctx.retail.table(path), "ability_bag")
        need = get(bag, "ui_direction_requirement")
        if not need or need == "nondirectional":
            continue
        stem = stem_of(path)
        site = ctx.source.mentions(stem) or kits.get(stem)
        how = None
        if stem in strikes:
            how = f"row in {rule['table']}"
        for aimed in rule["aimed"]:
            if how is None and fnmatchcase(stem, aimed["match"]) and any(ctx.source.find(aimed["symbol"])):
                if (not aimed.get("kit_only") or _carried_by_squad(ctx, path)) and (not aimed.get("named") or ctx.source.mentions(stem)):
                    how = aimed["how"]
        row = {"ability": stem, "direction": need, "target": get(bag, "target"),
               "exposure": ctx.graph.level(path), "poz2": how or ("aimed at a point" if site else "not named"),
               "site": site}
        everything.append(row)
        if ctx.graph.level(path) == "mp_other" and not ctx.graph.parent.get(path):
            row["exposure"] = "unreachable"  # nothing in a match hands it out
        if how is None and need == "directional":
            unaimed["named" if site else "absent"].append((path, row))
    done = sum(1 for row in everything if row["poz2"] not in ("aimed at a point", "not named"))
    for state, members in unaimed.items():
        live = [(path, row) for path, row in members if row["exposure"] != "unreachable"]
        if not live:
            continue
        text = ("{} in POZ2, but the order carries a point and no direction" if state == "named"
                else "{} not named anywhere in POZ2, so no direction can be given").format(verb(len(live), "is", "are"))
        ctx.add("structure", f"directional-abilities-{state}", "directional-ability-targeting",
                f"{len(everything)} retail abilities ask for a direction; POZ2 aims {done} of them. "
                f"{len(live)} more that a match can reach {text}. Neither field is read.",
                {"file": live[0][0], "path": "ability_bag/ui_direction_requirement",
                 "value": [row for _, row in live], "all": everything, "total": len(everything)},
                {"site": ctx.source.const_site(rule["table"], rule["crate"]),
                 "value": f"{len(strikes)} air strikes listed by hand"},
                paths=[path for path, _ in live], confidence="unread")


def embedded_names(ctx):
    """Blueprint names inside the JSON snapshots compiled into the simulation."""
    names = {}
    for path in sorted((REPO / "crates" / "poz2-sim" / "src").rglob("*.json")):
        for name in re.findall(r'"([A-Za-z0-9_\-]{6,})"', path.read_text(encoding="utf-8", errors="replace")):
            names.setdefault(name.lower(), path.relative_to(REPO).as_posix())
    return names


def _carried_by_squad(ctx, ability):
    """Some playable squad or its entities lists the ability."""
    if not hasattr(ctx, "carried"):
        ctx.carried = {}
        for squad in ctx.graph.reachable("sbps", playable=True):
            for holder in [squad] + [entity for entity, _ in ctx.derive.loadout(squad)]:
                for target in ctx.graph.edges(holder):
                    if target.startswith("abilities/"):
                        ctx.carried.setdefault(target, set()).add(squad)
    return ctx.carried.get(ability)


# -- hardpoints ---------------------------------------------------------------


def classify(body, stem, parent, primary, upgrade):
    """What `SecondaryMount::classify` answers for one gun."""
    def truth(part):
        if '"' in part:
            return any(word in stem for word in re.findall(r'"([^"]+)"', part))
        return parent == primary if "parent_hardpoint" in part else upgrade and "from_upgrade" in part
    return (decide(body, truth) or "").rsplit("::", 1)[-1]


def guns_of(ctx, hull):
    """Hardpoints of a vehicle: index, parent, first weapon, origin, whether several weapons."""
    out = []
    for index, point in enumerate(children(get(ctx.retail.table(hull), "combat_ext", "hardpoints")), 1):
        weapons = [entry for entry in children(get(point, "weapon_table"), "weapon") if get(entry, "weapon")]
        if not weapons:
            continue
        origin = get(weapons[0], "origin")
        parent = get(point, "parent_hardpoint")
        out.append({"hardpoint": index, "parent": int(-1 if parent is None else parent),
                    "weapon": stem_of(get(weapons[0], "weapon")), "weapons": len(weapons),
                    "origin": [round(get(origin, axis) or 0.0, 3) for axis in "xyz"]})
    return out


def hardpoints(ctx):
    rule = ctx.structure["hardpoints"]
    crate = rule["crate"]
    declaration = None
    for file in ctx.source.crate(crate):
        found = re.search(rf"pub struct {rule['struct']}\s*\{{(.*?)\n\}}", file.code, re.S)
        if found:
            declaration = (f"{file.name}:{file.line(found.start())}", found.group(1))
            break
    if not declaration:
        ctx.missing_symbol("hardpoints", rule["struct"])
        return
    site, body = declaration
    kept = re.findall(r"pub\s+(\w+)\s*:", body)
    lost = [name for name, hints in rule["keeps"].items()
            if not any(hint in field for field in kept for hint in hints)]
    where, code = ctx.source.function(rule["classifier"], crate, near=rule["file"])
    if not code:
        ctx.missing_symbol("hardpoints", rule["classifier"])
        return
    _, dummy_code = ctx.source.function(rule["dummy"], crate)
    dummy = re.findall(r'"([^"]+)"', dummy_code)
    turret = set(rule["turret_mounts"])

    def picks_targets(gun):
        path = ctx.retail.resolve("weapon", gun["weapon"])
        bag = get(ctx.retail.table(path[0]), "weapon_bag") if path else None
        return bool(get(bag, "damage", "max")) and get(bag, "behaviour", "enable_auto_target_search") is not False

    def turns_all_round(gun):
        path = ctx.retail.resolve("weapon", gun["weapon"])
        arc = get(ctx.retail.table(path[0]), "weapon_bag", "tracking", "normal") if path else None
        return abs(get(arc, "max_left") or 0) >= 180 and abs(get(arc, "max_right") or 0) >= 180

    armed, wrong, extra = {}, [], []
    for squad in ctx.graph.reachable("sbps", playable=True):
        if not ctx.derive.is_vehicle(squad):
            continue
        hull = ctx.derive.hull(squad)
        if get(ctx.retail.table(hull), "flight_ext") is not None:
            continue
        real = [gun for gun in guns_of(ctx, hull) if not any(part in gun["weapon"] for part in dummy)]
        if not real:
            continue
        # The loader also skips weapons that never pick a target themselves.
        real = real[:1] + [gun for gun in real[1:] if picks_targets(gun)]
        if len(real) < 2:
            continue
        armed[hull] = real
        primary = real[0]["hardpoint"]
        for gun in real[1:]:
            mount = classify(code, gun["weapon"], gun["parent"], primary, False)
            rides = gun["parent"] == primary
            turns = mount in turret or (mount == "RearTurret" and "turret" in gun["weapon"])
            if rides != turns and not (turns and gun["parent"] < 1 and turns_all_round(gun)):
                wrong.append((hull, gun, mount, primary))
            if gun["weapons"] > 1:
                extra.append(hull)
    if lost and armed:
        names = {stem_of(hull): guns for hull, guns in armed.items()}
        ctx.add("structure", "hardpoint-fields-dropped", "vehicle-hardpoints",
                f"{len(armed)} vehicles carry two or more real guns. The struct POZ2 keeps for each extra gun "
                f"has no {', no '.join(f'`{name}`' for name in lost)}. What a gun turns with is decided from its name "
                "first, then from whether its parent is the main gun; where it sits is not known.",
                {"file": next(iter(armed)), "path": "combat_ext/hardpoints", "value": names},
                {"site": site, "value": kept}, paths=armed)
    if wrong:
        value = [{"vehicle": stem_of(hull), "weapon": gun["weapon"], "parent_hardpoint": gun["parent"],
                  "retail": ("turns with the main gun" if gun["parent"] == primary else
                             f"turns with hardpoint {gun['parent']}" if gun["parent"] > 0 else "has its own mount"),
                  "poz2": f"{mount}, with the main gun on hardpoint {primary}"} for hull, gun, mount, primary in wrong]
        ctx.add("structure", "hardpoint-mount-mismatch", "vehicle-hardpoints",
                f"{plural(len(wrong), 'gun')} on {plural(len({w[0] for w in wrong}), 'vehicle')} "
                f"{verb(len(wrong), 'turns', 'turn')} with something else in POZ2 than the parent hardpoint retail names: "
                + "; ".join(f"`{row['weapon']}` on `{row['vehicle']}` {row['retail']}" for row in value[:4]) + ".",
                {"file": wrong[0][0], "path": "combat_ext/hardpoints/hardpoint/parent_hardpoint", "value": value},
                {"site": where, "value": "mount chosen by words in the name"},
                paths={item[0] for item in wrong}, confidence="suspect")
    if extra:
        ctx.add("structure", "hardpoint-second-weapon", "vehicle-hardpoints",
                f"{plural(len(set(extra)), 'vehicle')} list several weapons on one hardpoint; the loader takes the first.",
                {"file": extra[0], "path": "combat_ext/hardpoints/hardpoint/weapon_table", "value": None},
                {"site": site, "value": "first weapon only"}, paths=set(extra))


def weapon_swaps(ctx):
    """Vehicle upgrades that put a gun where another one sits, or take one away."""
    names = {name: ctx.source.mentions(name) for name in ("add_weapon", "remove_weapon", "slot_item_add")}
    rows, paths = [], set()
    for squad in ctx.graph.reachable("sbps", playable=True):
        if not ctx.derive.is_vehicle(squad):
            continue
        hull = ctx.derive.hull(squad)
        sits = {gun["hardpoint"]: gun["weapon"] for gun in guns_of(ctx, hull)}
        for upgrade in sorted({target for holder in (squad, hull) for target in ctx.graph.edges(holder)
                               if target.startswith("upgrade/")}):
            fits, takes, states = [], [], []
            for _, ref, block in refs(get(ctx.retail.table(upgrade), "upgrade_bag", "actions")):
                name = ref.rsplit("\\", 1)[-1].removesuffix(".lua")
                point = get(block, "hardpoint")
                if name == "add_weapon":
                    fits.append({"weapon": stem_of(get(block, "weapon", "weapon")), "hardpoint": int(point or 0),
                                 "replaces": sits.get(int(point or 0))})
                elif name == "remove_weapon":
                    takes.append({"hardpoint": int(point or 0), "weapon": sits.get(int(point or 0))})
                elif name == "animator_set_state":
                    states.append(f"{get(block, 'state_machine_name')}={get(block, 'do_action_state_name')}")
            if takes or any(fit["replaces"] for fit in fits):
                paths.add(squad)
                rows.append({"vehicle": stem_of(squad), "upgrade": stem_of(upgrade), "fits": fits, "removes": takes,
                             "model_states": states, "poz2_names_upgrade": ctx.source.mentions(stem_of(upgrade))})
    if rows:
        ctx.add("structure", "upgrade-weapon-swaps", "upgrade-weapon-swaps",
                f"{plural(len(rows), 'vehicle upgrade')} put a new gun on a hardpoint that already holds one, or empty one: "
                + ", ".join(f"`{row['upgrade']}`" for row in rows) + ". "
                + "POZ2 reads the weapon actions in one place for guns fitted at the start and handles most of these packages "
                "each in its own code, so check that the old gun, the model state and the hardpoint all follow.",
                {"file": min(paths), "path": "upgrade_bag/actions", "value": rows},
                {"site": names["add_weapon"], "value": names}, paths=paths, confidence="suspect")


# -- props ----------------------------------------------------------------------


def props(ctx):
    table = ctx.source.const("RETAIL_PROP_CRUSH", crate="poz2-map")
    site, body = ctx.source.function("damage_objects_near", "poz2-map")
    if not body or not isinstance(table, list):
        ctx.missing_symbol("prop damage", "damage_objects_near / RETAIL_PROP_CRUSH")
    else:
        tier = {str(row[0]).lower(): (row[1].leaf if isinstance(row[1], Name) else row[1]) for row in table}
        breaks, armored, values = [], [], set()
        flat = re.search(r"crush_tier\s*(?:<|>=)\s*CrushTier::Heavy", body)
        for path in ctx.graph.reachable("ebps_props"):
            health = get(ctx.retail.table(path), "health_ext")
            hp, armor = get(health, "hitpoints"), get(health, "armor")
            if "/buildings/" in path or not hp or get(health, "is_invincible") is True:
                continue
            if tier.get(stem_of(path)) in ("Light", "Medium") and flat:
                breaks.append(path)
                values.add(hp)
            elif armor and armor > 1.0 and tier.get(stem_of(path)) in ("Heavy", "Uncrushable"):
                armored.append(path)
        if breaks:
            samples = {stem_of(path): get(ctx.retail.table(path), "health_ext", "hitpoints") for path in breaks[:20]}
            ctx.add("structure", "prop-hitpoints", "map-prop-durability",
                    f"{len(breaks)} light and medium props have hit points in retail ({len(values)} different values, "
                    f"{number(min(values))} to {number(max(values))}). In POZ2 any blast inside the radius removes them "
                    "whatever their hit points.",
                    {"file": breaks[0], "path": "health_ext/hitpoints", "value": samples},
                    {"site": site, "value": "props below CrushTier::Heavy are removed whole"}, paths=breaks)
        if armored and "armor" not in body and not ctx.source.mentions("retail_prop_durability", ("poz2-sim",)):
            ctx.add("structure", "prop-armor", "map-prop-durability",
                    f"{len(armored)} heavy props have armor above 1 in retail. POZ2 subtracts the full blast damage from them.",
                    {"file": armored[0], "path": "health_ext/armor",
                     "value": dict(Counter(number(get(ctx.retail.table(p), "health_ext", "armor")) for p in armored).most_common(12))},
                    {"site": site, "value": "damage is subtracted as is"}, paths=armored)

    flags = Counter()
    odd, kinds, covers, unusual = [], Counter(), [], []
    table = ctx.source.const("RETAIL_PROP_COVER", crate="poz2-map")
    listed = {str(row[0]).lower() for row in table} if isinstance(table, list) else set()
    for path in ctx.graph.reachable("ebps_props"):
        cover = get(ctx.retail.table(path), "obj_cover_ext")
        if cover is None or "/buildings/" in path:
            continue
        covers.append(path)
        flag = (get(cover, "is_cover_directional") is True, get(cover, "is_shoot_through") is True)
        flags[flag] += 1
        if flag != (True, False):
            unusual.append(path)  # POZ2 takes every cover prop for one with a side that stops shots
        kind = get(cover, "cover_type")
        if stem_of(path) not in listed and kind and kind not in ctx.derive.COVER_LEVEL and kind != "tp_open":
            odd.append(path)
            kinds[kind] += 1
    unread = [name for name in ("is_cover_directional", "is_shoot_through") if not ctx.source.mentions(name)]
    if unread and covers:
        ctx.add("structure", "cover-flags", "map-prop-cover-flags",
                f"{len(covers)} cover props say whether their cover has a side and whether shots pass through. "
                f"{flags[(True, False)]} have a side and stop shots, {flags[(True, True)]} have a side and let them through, "
                f"{flags[(False, True)]} only let them through, {flags[(False, False)]} do neither. "
                f"POZ2 reads {'neither flag' if len(unread) == 2 else 'one of the flags'} and treats all of them like the first kind, "
                f"which is wrong for {len(unusual)}.",
                {"file": covers[0], "path": "obj_cover_ext", "value": {
                    f"directional={d}, shoot_through={t}": n for (d, t), n in flags.items()}},
                {"site": ctx.source.const_site("RETAIL_PROP_COVER", "poz2-map"), "value": "(stem, level)"}, paths=unusual)
    if odd:
        ctx.add("structure", "cover-types", "map-prop-cover-flags",
                f"{plural(len(odd), 'prop')} give a cover type the table cannot hold: "
                + ", ".join(f"{kind} ({count})" for kind, count in kinds.most_common()) + ".",
                {"file": odd[0], "path": "obj_cover_ext/cover_type", "value": {stem_of(p): get(ctx.retail.table(p), "obj_cover_ext", "cover_type") for p in odd}},
                {"site": ctx.source.const_site("RETAIL_PROP_COVER", "poz2-map"), "value": "level 1 or 2"}, paths=odd)


# -- squads -----------------------------------------------------------------------


def _several_buttons(ctx, names):
    """More than one button: variants of an ability share its place on the card, and hidden ones have none."""
    places = {get(ctx.retail.table(ctx.retail.resolve("abilities", name)[0]), "ability_bag", "ui_position") for name in names}
    return len({place for place in places if place is not None and place >= 0}) > 1


def shared_timers(ctx):
    rule = ctx.structure["shared_timers"]
    rows = ctx.source.const(rule["table"], crate=rule["crate"])
    if not isinstance(rows, list):
        ctx.missing_symbol("shared timers", rule["table"])
        return
    ours = {str(row[0]).lower(): {str(name).lower() for name in row[1]} for row in rows}
    groups = Counter()
    member = {}
    for path in ctx.graph.reachable("abilities"):
        timer = get(ctx.retail.table(path), "ability_bag", "shared_timer")
        if timer:
            groups[timer] += 1
            member[path] = timer
    _carried_by_squad(ctx, "")
    held = defaultdict(lambda: defaultdict(set))
    for ability, squads in ctx.carried.items():
        if ability in member:
            for squad in squads:
                held[squad][member[ability]].add(stem_of(ability))
    missing, differ = {}, {}
    for squad, timers in held.items():
        shared = {timer: names for timer, names in timers.items() if _several_buttons(ctx, names)}
        if not shared:
            continue
        listed = ours.get(stem_of(squad))
        want = {timer: sorted(names) for timer, names in shared.items()}
        if listed is None:
            missing[squad] = want
        elif not any(listed == names for names in shared.values()):
            differ[squad] = {"retail": want, "poz2": sorted(listed)}
    site = ctx.source.const_site(rule["table"], rule["crate"])
    base = {"file": next(iter(member), ""), "path": "ability_bag/shared_timer", "groups": dict(groups.most_common())}
    if missing:
        ctx.add("structure", "shared-timers-missing", "shared-ability-timers",
                f"Retail has {len(groups)} shared recharge groups over {sum(groups.values())} abilities. "
                f"{plural(len(missing), 'playable squad')} hold two or more buttons of one group and have no row in "
                f"`{rule['table']}`, which lists {len(ours)} squads. Unless other code shares the recharge, using one leaves the others ready.",
                {**base, "value": {stem_of(squad): want for squad, want in missing.items()}},
                {"site": site, "value": f"{len(ours)} squads by hand"}, paths=missing, confidence="unread")
    if differ:
        ctx.add("structure", "shared-timers-differ", "shared-ability-timers",
                f"{plural(len(differ), 'row')} of `{rule['table']}` list other abilities than the squad's retail group.",
                {**base, "value": {stem_of(squad): row for squad, row in differ.items()}},
                {"site": site, "value": None}, paths=differ, confidence="unread")


def capture(ctx):
    covered = ctx.covered("capture")
    rows = {}
    for path in ctx.graph.reachable("sbps", playable=True):
        ext = get(ctx.retail.table(path), "squad_capture_strategic_point_ext")
        take, revert = get(ext, "capture_rate_multiplier"), get(ext, "revert_rate_multiplier")
        # A vehicle with rate 0 cannot capture at all, and POZ2 has that rule.
        if ext is not None and take and (take, revert) != (1.0, 1.0) and stem_of(path) not in covered:
            rows[path] = (take, revert)
    site, _ = ctx.source.function(ctx.structure["capture"]["site"], "poz2-sim")
    if rows and not ctx.source.mentions("capture_rate_multiplier"):
        ctx.add("structure", "capture-rates", "capture-rates",
                f"{plural(len(rows), 'playable squad')} {verb(len(rows), 'captures or reverts', 'capture or revert')} faster than "
                f"normal in retail (rates {', '.join(sorted({number(v) for pair in rows.values() for v in pair if v not in (None, 1.0)}))}) "
                f"and at normal speed in POZ2. It does not read the field; {plural(len(covered), 'other squad has', 'other squads have')} "
                "the rate typed in.",
                {"file": next(iter(rows)), "path": "squad_capture_strategic_point_ext/capture_rate_multiplier",
                 "value": {stem_of(p): {"capture": number(take), "revert": number(revert)} for p, (take, revert) in rows.items()}},
                {"site": site, "value": "rates typed in per squad"}, paths=rows)


def crush(ctx):
    rule = ctx.structure["crush"]
    site, body = ctx.source.function(rule["function"], rule["crate"])
    if not body:
        ctx.missing_symbol("vehicle crush class", rule["function"])
        return
    lists = {name: re.findall(r'"([^"]+)"', items)
             for name, items in re.findall(r"const\s+(\w+)\s*:[^=]*=\s*&?\[(.*?)\]\s*;", body, re.S)}
    if not lists:
        ctx.missing_symbol("vehicle crush class lists", rule["function"])
        return

    def tier(key):
        return (decide(body, lambda part: any(word in key for word in lists.get(part.split(".")[0].strip(), ())))
                or "").rsplit("::", 1)[-1]

    wrong = {}
    for path in ctx.graph.reachable("sbps", playable=True):
        hull = ctx.derive.hull(path)
        if not hull or not ctx.derive.is_vehicle(path) or get(ctx.retail.table(hull), "flight_ext") is not None:
            continue
        mode = get(ctx.retail.table(hull), "crush_ext", "default_crush_mode")
        if not mode:
            continue
        names = {" ".join((ctx.retail.text(get(get(block, "info"), "screen_name")) or "").split())
                 for block in children(get(ctx.retail.table(path), "squad_ui_ext", "race_list"))} or {""}
        want = mode.removeprefix("crush_").title()
        got = set()
        for name in names:
            key = re.sub(r"[- .]", "_", f"{stem_of(path)} {name}".lower())
            got.add(tier(key))
        if want not in got:
            wrong[path] = {"retail": mode, "poz2": sorted(got)}
    if wrong:
        ctx.add("structure", "vehicle-crush-class", "vehicle-crush-class",
                f"{plural(len(wrong), 'vehicle')} {verb(len(wrong), 'crushes', 'crush')} in another class than retail's `default_crush_mode`, "
                "because the class is picked by parts of the name.",
                {"file": next(iter(wrong)), "path": "crush_ext/default_crush_mode",
                 "value": {stem_of(p): row for p, row in wrong.items()}},
                {"site": site, "value": f"{sum(map(len, lists.values()))} name parts"}, paths=wrong, confidence="unread")


def suppression(ctx):
    profiles = defaultdict(list)
    keys = ("suppressed_activate_threshold", "suppressed_recover_threshold", "pin_down_activate_threshold",
            "pin_down_recover_threshold", "recover_rate", "noncombat_delay", "noncombat_recover_multiplier")
    immune = []
    for path in ctx.graph.reachable("sbps", playable=True):
        block = get(ctx.retail.table(path), "squad_combat_behaviour_ext", "suppression")
        if block is None or ctx.derive.is_vehicle(path):
            continue
        if get(block, "can_be_suppressed") is False:
            immune.append(path)
            continue
        cover = tuple(sorted((key, number(value)) for (key, _), value in
                             ((where, value) for where, value in walk(get(block, "cover_info") or ()) if len(where) == 2)
                             if key in ("tp_heavy", "tp_light", "tp_open", "tp_negative", "tp_garrison_cover")))
        profiles[tuple(number(get(block, key)) for key in keys) + cover].append(path)
    if len(profiles) > 1 and not ctx.source.mentions("suppressed_activate_threshold"):
        usual, common = max(profiles.items(), key=lambda item: len(item[1]))
        others = [path for members in profiles.values() if members is not common for path in members]
        differs = sorted({key for profile in profiles for key, a, b in
                          zip(keys + tuple(name for name, _ in profile[len(keys):]),
                              profile[:len(keys)] + tuple(v for _, v in profile[len(keys):]),
                              usual[:len(keys)] + tuple(v for _, v in usual[len(keys):])) if a != b})
        value = [{"squads": sorted(stem_of(p) for p in members)[:12], "count": len(members),
                  **dict(zip(keys, profile)), "cover": dict(profile[len(keys):])}
                 for profile, members in sorted(profiles.items(), key=lambda kv: -len(kv[1]))]
        ctx.add("structure", "suppression-profiles", "squad-suppression",
                f"Playable foot squads use {len(profiles)} different suppression profiles (thresholds, recovery rate, "
                f"recovery in cover). POZ2 has one set of constants; {len(others)} squads differ from the most common profile, in: {', '.join(differs)}.",
                {"file": common[0], "path": "squad_combat_behaviour_ext/suppression", "value": value},
                {"site": ctx.source.const_site("SUPPRESSION_NONCOMBAT_DELAY_SECS"), "value": "global constants"}, paths=others)
    rule = ctx.structure["suppression"]
    listed = ctx.source.const(rule["name_list"], crate="poz2-sim")
    if not isinstance(listed, list):
        ctx.missing_symbol("suppression immunity", rule["name_list"])
        return
    covered = ctx.covered("suppression")
    lost = [path for path in immune if stem_of(path) not in covered and role_for(ctx, path) != rule["immune_role"]
            and not any(str(part) in stem_of(path) for part in listed)]
    if lost:
        ctx.add("structure", "suppression-immunity", "squad-suppression",
                f"Retail never suppresses {', '.join(f'`{stem_of(path)}`' for path in lost)}. POZ2 does: the names match no "
                f"entry of `{rule['name_list']}`, which lists parts of names.",
                {"file": lost[0], "path": "squad_combat_behaviour_ext/suppression/can_be_suppressed", "value": False},
                {"site": ctx.source.const_site(rule["name_list"]), "value": f"{len(listed)} name parts"}, paths=lost,
                confidence="unread", fix_class="S")


def priority(ctx):
    prefix = "weapon/weapon_bag/priority/"
    unread = [path for path, entry in ctx.entries.items()
              if path.startswith(prefix) and entry["disposition"] not in READ and path in ctx.fields]
    weapons = [path for path in ctx.graph.reachable("weapon", playable=True)
               if get(ctx.retail.table(path), "weapon_bag", "priority") is not None]
    if not unread or not weapons:
        return
    file = ctx.source.file(ctx.structure["target_choice"]["file"])
    if not file:
        ctx.missing_symbol("target choice", ctx.structure["target_choice"]["file"])
    ctx.add("structure", "target-priority", "target-priority",
            f"{len(weapons)} weapons carry weights for choosing a target. POZ2 has its own target choice and does not read "
            + ", ".join(f"`{path.removeprefix(prefix)}`" for path in unread) + ", nor `weapon_priority` on targets.",
            {"file": weapons[0], "path": "weapon_bag/priority",
             "value": {path.removeprefix(prefix): spread(ctx.fields[path]) for path in unread}},
            {"site": file.name if file else None, "value": "hand-written scoring"}, paths=weapons, confidence="unread")


def tuning(ctx):
    path = "tuning/tuning.rgd"
    table = ctx.retail.table(path)
    loads = list(ctx.source.find(r'"[^"\n]*tuning(?:/|\\\\)tuning'))
    copies, drift = [], []
    for rule in ctx.structure["constant"]:
        value = get(table, *rule["retail"].split("/"))
        ours = ctx.source.const(rule["poz2"])
        site = ctx.source.const_site(rule["poz2"])
        if site is None:
            ctx.missing_symbol("tuning constant", rule["poz2"])
            continue
        row = {"path": rule["retail"], "retail": number(value) if value is not None else None, "poz2": ours,
               "constant": rule["poz2"], "site": site}
        copies.append(row)
        if value is None or not tablecheck.same(ours, value):
            drift.append(row)
    if not loads:
        count = sum(1 for _ in walk(table))
        everywhere = len(ctx.graph.reachable("sbps", playable=True))
        blank = next((row for row in copies if row["path"] == "combat/point_blank_range"), None)
        ctx.add("structure", "tuning-never-loaded", "tuning-rgd-unread",
                f"POZ2 never opens `{path}` ({count} values). {plural(len(copies), 'value')} known to come from it "
                + ("are" if len(copies) != 1 else "is") + " typed into the source by hand"
                + (f", among them the point-blank range (`combat/point_blank_range` = {blank['retail']}, "
                   f"`{blank['constant']}` = {blank['poz2']})" if blank else "") + ".",
                {"file": path, "path": "combat/point_blank_range" if blank else "", "value": copies},
                {"site": blank["site"] if blank else None, "value": "hand-typed constants"},
                affected=[row["path"] for row in copies], count=count, reach=everywhere, exposure="core_roster")
    if drift:
        ctx.add("structure", "tuning-constant-differs", "tuning-rgd-unread",
                f"{plural(len(drift), 'hand-typed constant')} no longer match the tuning file.",
                {"file": path, "path": drift[0]["path"], "value": drift}, {"site": drift[0]["site"], "value": drift[0]["poz2"]},
                affected=[row["constant"] for row in drift], reach=len(drift), exposure="core_roster", fix_class="S")


# -- text ------------------------------------------------------------------------------


def clean(text):
    return " ".join((text or "").split())


def role_rows(ctx):
    """(army, role) -> name and description of the built-in roster."""
    rule = ctx.structure["text"]
    site, body = ctx.source.function(rule["roster_function"], rule["crate"])
    rows = {}
    pattern = re.compile(r'\(\s*Faction::(\w+)\s*,\s*SquadRole::(\w+)\s*\)\s*,\s*mk_unit\(\s*SquadRole::\w+\s*,\s*"((?:[^"\\]|\\.)*)"\s*,\s*"((?:[^"\\]|\\.)*)"', re.S)
    for match in pattern.finditer(body):
        rows[(match.group(1), match.group(2))] = (clean(match.group(3)), clean(re.sub(r"\\\s+", " ", match.group(4))))
    # The other armies: a list of names per army, in the order the loop below it hands out roles.
    prose = {}
    sentences = [(start, clean(words)) for start, _, words in tokens(body) if words and len(words.split()) > 2]
    for match in re.finditer(r"mk_unit\(\s*SquadRole::(\w+),\s*(?!\")\w", body):
        after = next((words for start, words in sentences if start > match.start()), "")
        prose[match.group(1)] = after
    blocks = list(re.finditer(r"Faction::(\w+),\s*\[", body))
    for block, following in zip(blocks, blocks[1:] + [None]):
        names = re.findall(r'\(\s*"([^"]+)"\s*,\s*row\(', body[block.end(): following.start() if following else len(body)])
        for role, name in zip(prose, names):
            rows.setdefault((block.group(1), role), (clean(name), prose[role]))
    return site, rows


def role_for(ctx, squad_path):
    """What `role_for_sbps` answers for one squad file."""
    rule = ctx.structure["text"]
    if not hasattr(ctx, "role_body"):
        _, ctx.role_body = ctx.source.function(rule["role_function"], rule["crate"])
    stem, whole = stem_of(squad_path), f"attrib/{squad_path}"

    def truth(part):
        return any(word in (whole if "p.contains" in part else stem) for word in re.findall(r'"([^"]+)"', part))
    return (decide(ctx.role_body, truth) or "").rsplit("::", 1)[-1]


ARMY = {"soviet": "Soviet", "german": "Wehrmacht", "aef": "UsForces", "west_german": "Okw", "british": "British"}


def _same_unit(a, b):
    """Two spellings of one unit's name."""
    a, b = ({word for word in re.findall(r"[a-z0-9]+", name.lower()) if word not in ("squad", "team", "infantry")} for name in (a, b))
    return bool(a and b) and len(a & b) * 2 > min(len(a), len(b))


def written_descriptions(ctx):
    """Squad file -> {field: (text, site)} for descriptions written for one squad."""
    out = {}
    for file in ctx.source.crate(ctx.structure["text"]["crate"]):
        for match in re.finditer(r'"([a-z0-9_\-]+)"\s*=>\s*\{', file.code):
            found = ctx.retail.resolve("sbps", match.group(1))
            if not found:
                continue
            end = re.compile(r'\n        "[a-z0-9_\-]+"\s*(?:\||=>)').search(file.code, match.end())
            arm = file.code[match.end(): end.start() if end else match.end() + 4000]
            for written in re.finditer(r'\.(help_text|brief_text)\s*=\s*"((?:[^"\\]|\\.)*)"', arm, re.S):
                out.setdefault(found[0], {}).setdefault(written.group(1), (
                    clean(re.sub(r"\\\s*\n\s*", "", written.group(2))), f"{file.name}:{file.line(match.end() + written.start())}"))
    return out


def text(ctx):
    rule = ctx.structure["text"]
    site, rows = role_rows(ctx)
    if not rows:
        ctx.missing_symbol("role-keyed text", rule["roster_function"])
    stats = ctx.source.file(rule["stats_file"])
    named = {word.lower() for word in stats.literals} if stats else set()
    written = written_descriptions(ctx)
    borrowed, blanks, differ = {}, {}, {}
    for path in ctx.graph.reachable("sbps", playable=True):
        infos = [get(block, "info") for block in children(get(ctx.retail.table(path), "squad_ui_ext", "race_list"))]
        hull = ctx.derive.hull(path)
        if not infos or (hull and get(ctx.retail.table(hull), "flight_ext") is not None):
            continue
        names, helps, briefs = ({clean(ctx.retail.text(get(info, key))) for info in infos} - {""}
                                for key in ("screen_name", "help_text", "brief_text"))
        if not names:
            continue
        name = sorted(names)[0]
        own = written.get(path, {})
        for field, theirs in (("help_text", helps), ("brief_text", briefs)):
            if field in own and own[field][0] not in theirs:
                differ[path] = {"field": field, "poz2": own[field][0], "retail": (sorted(theirs) or [""])[0],
                                "site": own[field][1], "stays_on_screen": not theirs}
        races = ctx.graph.race(path)
        folder = path.split("/")[2] if path.startswith("sbps/races/") else None
        army = ARMY.get(races[0] if len(races) == 1 else folder)
        role = role_for(ctx, path)
        prose = rows.get((army, role))
        if not prose or own or stem_of(path) in named or any(_same_unit(prose[0], other) for other in names):
            continue  # it has a row of its own, or the role's row is this unit
        borrowed[path] = {"name": name, "role": role, "text_of": prose[0], "text": prose[1],
                          "retail_text": (sorted(helps) or [""])[0]}
        if not briefs:
            blanks[path] = {"name": name, "shows_text_of": prose[0], "text": prose[1], "help_text_in_retail": bool(helps)}
    if borrowed:
        example = next((path for path in borrowed if "zis_6" in path), next(iter(borrowed)))
        ctx.add("structure", "role-keyed-text", "role-keyed-text",
                f"POZ2 keeps {len(rows)} descriptions per army and role. For {plural(len(borrowed), 'playable squad')} the role's "
                f"row describes another unit: `{stem_of(example)}` gets the text of the {borrowed[example]['text_of']}. It shows "
                "when the game files are not loaded or retail leaves a text empty.",
                {"file": example, "path": "squad_ui_ext/race_list/*/info/help_text",
                 "value": {stem_of(p): row for p, row in borrowed.items()}},
                {"site": site, "value": f"{len(rows)} rows keyed (Faction, SquadRole)"}, paths=borrowed,
                confidence="suspect")
    if blanks:
        ctx.add("structure", "blank-retail-text", "role-keyed-text",
                f"{plural(len(blanks), 'playable squad')} {verb(len(blanks), 'has', 'have')} no brief text in retail and a role row "
                "about another unit. The loader does not clear the built-in brief when the retail one is empty, so the wrong "
                "description can stay on screen.",
                {"file": next(iter(blanks)), "path": "squad_ui_ext/race_list/*/info/brief_text",
                 "value": {stem_of(p): row for p, row in blanks.items()}},
                {"site": site, "value": "an empty text does not replace the fallback"}, paths=blanks, confidence="unread")
    if differ:
        kept = [path for path, row in differ.items() if row["stays_on_screen"]]
        ctx.add("structure", "hand-written-descriptions", "hardcoded-text",
                f"{plural(len(differ), 'squad')} {verb(len(differ), 'has a description', 'have descriptions')} written in the source that "
                f"{verb(len(differ), 'differs', 'differ')} from the string file. {len(kept)} stay on screen with the game loaded, "
                "because retail leaves that text empty; the others show only without the game files.",
                {"file": next(iter(differ)), "path": "squad_ui_ext/race_list/*/info",
                 "value": {stem_of(p): row for p, row in differ.items()}},
                {"site": next(iter(differ.values()))["site"], "value": len(differ)}, paths=differ, confidence="suspect")
    prose_census(ctx)


_SENTENCE = re.compile(r"^[A-Z][^{}\\\n]*\b[a-z]{2,}\b[^{}\\\n]*$")
_NOT_SHOWN = re.compile(r"(?:expect|panic!|assert\w*!|unreachable!|warn!|info!|error!|debug!|eprintln!|println!|reason\s*=)\s*\(?\s*$")


def prose_census(ctx):
    """English sentences in the simulation that are not in the string file."""
    known = {clean(value).lower() for value in ctx.retail.ucs.values()}
    found = defaultdict(list)
    for file in ctx.source.crate("poz2-sim"):
        for start, _, body in tokens(file.code):
            if not body or len(body.split()) < 5 or not _SENTENCE.match(body):
                continue
            before = file.code[max(0, start - 60): start]
            if _NOT_SHOWN.search(before) or clean(body).lower() in known:
                continue
            found[file.name].append((file.line(start), clean(body)))
    total = sum(len(rows) for rows in found.values())
    if total:
        ranked = sorted(found.items(), key=lambda kv: -len(kv[1]))
        ctx.add("structure", "english-in-the-simulation", "hardcoded-text",
                f"{total} English sentences in {plural(len(found), 'simulation file')} are not in retail's string file. "
                "Some are POZ2's own interface text; the rest should be a string id.",
                {"file": "RelicCoH2.English.ucs", "path": "", "value": None},
                {"site": f"{ranked[0][0]}:{ranked[0][1][0][0]}",
                 "value": {name: [f"{line}: {body[:140]}" for line, body in rows[:12]] for name, rows in ranked[:15]}},
                affected=[name for name, _ in ranked], count=total, reach=total ** 0.5, exposure="core_roster",
                confidence="suspect")


def structure(ctx):
    for check in (exclusivity, flattened_trees, directional, hardpoints, weapon_swaps, props, shared_timers,
                  capture, crush, suppression, priority, tuning, text):
        check(ctx)


# ---------------------------------------------------------------------------
# 3. Tables
# ---------------------------------------------------------------------------


def tables(ctx):
    results, rules = tablecheck.check_all(ctx.source, ctx.retail, ctx.graph)
    ctx.tables = []
    for result in results:
        rule = result.rule
        name = f"{result.name} ({result.crate})"
        ctx.tables.append({
            "table": result.name, "crate": result.crate, "site": result.site, "rows": result.table_rows,
            "stale": len(result.stale), "missing": len(result.missing), "extra": len(result.extra),
            "coverage": rule.get("coverage", "full"), "error": result.error})
        if result.error:
            ctx.notes.append(f"table {name}: {result.error}")
            continue
        cluster = rule.get("cluster")
        severity, fix = rule.get("severity"), rule.get("fix_class")
        origin = result.origin
        covered = ctx.covered(result.name)
        result = result._replace(missing=[key for key in result.missing if key not in covered],
                                 extra=[key for key in result.extra if key not in covered])
        ctx.tables[-1].update(missing=len(result.missing), extra=len(result.extra))
        if result.stale:
            paths = [origin[key] for key, _ in result.stale]
            ctx.add("table", f"{result.name}-{result.crate[5:]}-stale", cluster or "stale-retail-tables",
                    f"{plural(len(result.stale), 'row')} of `{result.name}` {verb(len(result.stale), 'does', 'do')} not match the archive.",
                    {"file": paths[0], "path": ", ".join(result.columns),
                     "value": {key: [{"column": c, "poz2": a, "retail": b} for c, a, b in wrong] for key, wrong in result.stale[:60]}},
                    {"site": result.site, "value": f"{result.table_rows} rows"}, paths=paths, severity=severity, fix_class=fix)
        if result.missing:
            paths = [origin[key] for key in result.missing]
            explain = rule.get("explain", "")
            ctx.add("table", f"{result.name}-{result.crate[5:]}-missing", cluster or "incomplete-retail-tables",
                    f"{plural(len(result.missing), 'blueprint')} in play {verb(len(result.missing), 'has', 'have')} no row in `{result.name}` "
                    f"({result.table_rows} rows)" + (f": {explain}." if explain else "."),
                    {"file": paths[0], "path": ", ".join(result.columns), "value": result.missing[:200]},
                    {"site": result.site, "value": f"{result.table_rows} rows"}, paths=paths, severity=severity, fix_class=fix,
                    confidence="exact" if result.crate == "poz2-map" else "suspect")
        if result.extra:
            ctx.add("table", f"{result.name}-{result.crate[5:]}-extra", cluster or "stale-retail-tables",
                    f"{plural(len(result.extra), 'row')} of `{result.name}` {verb(len(result.extra), 'has', 'have')} no counterpart in the archive by the table's own rule.",
                    {"file": "", "path": ", ".join(result.columns), "value": result.extra}, {"site": result.site, "value": result.extra},
                    affected=result.extra, exposure="mp_other", reach=len(result.extra) * 0.3, severity=severity, fix_class=fix,
                    confidence="suspect")
    known = {(rule["name"], rule["crate"]) for rule in rules["table"]}
    loose = []
    for name, sites in ctx.source.consts.items():
        for file, start, _ in sites:
            if name.startswith("RETAIL_") and (name, file.crate) not in known and file.crate != "poz2-render":
                value = ctx.source.const(name, crate=file.crate)
                if isinstance(value, list) and len(value) > 2 and not isinstance(value, Call):
                    loose.append({"table": name, "rows": len(value), "site": f"{file.name}:{file.line(start)}"})
    if loose:
        ctx.add("table", "tables-without-a-rule", "incomplete-retail-tables",
                f"{plural(len(loose), 'embedded table')} {verb(len(loose), 'has', 'have')} no rule here to derive the rows from the archive, so nothing here can "
                "tell when one goes stale.",
                {"file": "", "path": "", "value": None}, {"site": loose[0]["site"], "value": loose},
                affected=[row["table"] for row in loose], exposure="core_roster", reach=len(loose), confidence="suspect")


# ---------------------------------------------------------------------------
# 4. Interpreters
# ---------------------------------------------------------------------------


def interpreters(ctx):
    """Every action, requirement and modifier type in play, by how often it is used."""
    uses = {kind: Counter() for kind in BLOCKS}
    weight = {kind: Counter() for kind in BLOCKS}
    holders = defaultdict(set)
    wraps = Counter()
    for path in ctx.graph.reachable():
        level = ctx.graph.exposure[path]
        for _, ref, block in refs(ctx.retail.table(path)):
            folder, _, tail = ref.partition("\\")
            if folder in BLOCKS:
                name = tail.removesuffix(".lua")
                uses[folder][name] += 1
                weight[folder][name] += EXPOSURE_WEIGHT[level]
                holders[(folder, name)].add(path)
                wraps[(folder, name)] += any(where and inner.startswith(tuple(BLOCKS)) for where, inner, _ in refs(block))
    rules = ctx.structure["interpreters"]
    cluster_of = {"action": "unhandled-actions", "requirements": "unhandled-requirements",
                  "modifiers": "unhandled-modifiers"}
    noun = {"action": "action", "requirements": "requirement", "modifiers": "modifier"}
    ctx.census = {}
    for folder, counter in uses.items():
        rows = []
        for name, count in counter.items():
            base = name.rsplit("\\", 1)[-1]
            shape = rules["by_shape"].get(base)
            entry = ctx.entries.get(f"{BLOCKS[folder]}/{name}/[used]") or {}
            rows.append({"type": f"{folder}\\{name}.lua", "uses": count, "weighted": round(weight[folder][name], 1),
                         "blueprints": len(holders[(folder, name)]), "named_in": None if base in rules["stepped_over"] else (
                             ctx.readers.names_block(base) or (shape and ctx.source.function(shape)[0])),
                         "stepped_over": base in rules["stepped_over"],
                         "wraps_others": wraps[(folder, name)] * 2 > count, "looks_only": entry.get("disposition") == "presentation"})
        rows.sort(key=lambda row: (-row["weighted"], row["type"]))
        ctx.census[folder] = rows
        for row in rows:
            if row["named_in"]:
                continue
            name = row["type"].split("\\", 1)[1].removesuffix(".lua")
            looks = row["looks_only"]
            ctx.add("interpreter", f"{noun[folder]}-{name}", "entity-presentation" if looks else cluster_of[folder],
                    f"{'Nothing carries out' if row['stepped_over'] else 'No code names'} the {noun[folder]} `{name}`. Retail uses it {row['uses']} times in "
                    f"{plural(row['blueprints'], 'reachable blueprint')}."
                    + (" One loader names it only to step over it." if row["stepped_over"] else "")
                    + (" It holds other blocks, and loaders that walk through unknown blocks still reach those."
                       if row["wraps_others"] else ""),
                    {"file": min(holders[(folder, name)], key=lambda p: (EXPOSURE_ORDER.index(ctx.graph.level(p)), p)),
                     "path": f"$REF = {row['type']}", "value": {"uses": row["uses"], "blueprints": row["blueprints"]}},
                    {"site": None, "value": "not named; the effect may still be written by hand"},
                    paths=holders[(folder, name)], confidence="suspect" if folder == "modifiers" or row["wraps_others"] else "unread")


def run(ctx):
    coverage(ctx)
    structure(ctx)
    tables(ctx)
    interpreters(ctx)
    return ctx.findings
