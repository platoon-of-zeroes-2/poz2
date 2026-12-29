"""The field ledger: every retail field a multiplayer match can touch, and what POZ2 does with it.

`inventory()` lists the fields from the archive. `classify()` gives each one a
disposition from the ordered rules in `parity/rules/ledger.toml`. `parity/field-ledger.toml`
stores the outcome in git: field paths and dispositions, never a retail value.

Dispositions
    consumed            access tracing saw the running game read it
    candidate_consumed  runtime code that opens blueprints names it, or an embedded `table` carries it
                        (text evidence only)
    presentation        only affects looks or sound, and the client does not read it yet
    unmodeled           affects play and nothing reads it; belongs to a cluster
    ignored             of no use to POZ2; carries a reason
    undecided           nobody has looked
"""

import re
import tomllib
from collections import Counter
from fnmatch import fnmatchcase

from graph import EXPOSURE_WEIGHT
from poz2_source import REPO, tokens
from retail_model import get, normal_key

LEDGER = REPO / "parity" / "field-ledger.toml"
RULES = REPO / "parity" / "rules"
DISPOSITIONS = ("consumed", "candidate_consumed", "presentation", "unmodeled", "ignored", "undecided")
READ = ("consumed", "candidate_consumed")
BANDS = ("near", "mid", "far")

# These building blocks appear anywhere. Each gets one section, whatever holds it.
BLOCKS = {"action": "@action", "requirements": "@requirement", "modifiers": "@modifier"}
# In these tables an unnamed key is a cover type, not a list index.
COVER_TABLES = {"cover_ext", "cover_table", "cover_formation_table", "cover_info"}
SAMPLE_LIMIT = 2000


def _by_use(item):
    """Most used first, and a fixed order between values used equally often."""
    return -item[1], type(item[0]).__name__, str(item[0])


class Field:
    """What the archive holds for one normalised path."""

    __slots__ = ("path", "files", "values", "levels", "samples")

    def __init__(self, path):
        self.path = path
        self.files = 0
        self.values = Counter()
        self.levels = Counter()
        self.samples = {}  # value -> some of the files that hold it

    @property
    def distinct(self):
        return len(self.values)

    @property
    def weight(self):
        """Affected blueprints, each counted by how prominent it is."""
        return sum(EXPOSURE_WEIGHT[level] * count for level, count in self.levels.items())

    @property
    def usual(self):
        """The most common value, or None for a yes/no field that only says "it is there"."""
        if self.path.endswith("]") or self.path.startswith("tuning/"):
            return None
        return min(self.values.items(), key=_by_use)[0]

    @property
    def deviating(self):
        """Blueprints that hold something else than the usual value."""
        usual = self.usual
        return self.files - (self.values[usual] if usual is not None else 0) or 1

    def common(self, limit):
        return [value for value, _ in sorted(self.values.items(), key=_by_use)[:limit]]

    def examples(self, limit=2000):
        usual = self.usual
        files = {file for value, held in self.samples.items() if usual is None or value != usual for file in held}
        return sorted(files)[:limit]

    @property
    def exposure(self):
        return max(self.levels, key=EXPOSURE_WEIGHT.get, default="unreachable")


def fields_of(table, base):
    """(section path, value) for one record, with typed blocks moved to their own section."""
    stack = [(base, table)]
    while stack:
        path, node = stack.pop()
        ref = get(node, "$REF")
        if isinstance(ref, str) and "\\" in ref:
            folder, _, tail = ref.lower().replace("/", "\\").partition("\\")
            section = BLOCKS.get(folder)
            if section:
                path = f"{section}/{tail.removesuffix('.lua')}"
                yield path + "/[used]", True
        keep_hex = path.rsplit("/", 1)[-1] in COVER_TABLES
        for key, value in node:
            name = key if keep_hex else normal_key(key)
            if isinstance(value, tuple):
                stack.append((f"{path}/{name}", value))
            elif key != "$REF" or not (isinstance(ref, str) and ref.lower().startswith(tuple(BLOCKS))):
                yield f"{path}/{name}", value


def inventory(retail, graph):
    """Normalised path -> Field, for the fields that vary between reachable blueprints."""
    fields = {}
    totals = Counter()
    for file in graph.reachable():
        base = retail.category[file]
        totals[base] += 1
        level = graph.exposure[file]
        seen = {}
        table = retail.table(file)
        for path, value in fields_of(table, base):
            seen.setdefault(path, set()).add(value)
        for key, value in table:
            if isinstance(value, tuple) and key.endswith("_ext"):
                seen.setdefault(f"{base}/{key}/[present]", set()).add(True)
        for path, values in seen.items():
            field = fields.get(path)
            if field is None:
                field = fields[path] = Field(path)
            field.files += 1
            field.levels[level] += 1
            for value in values:
                field.values[value] += 1
                held = field.samples.setdefault(value, [])
                if len(held) < SAMPLE_LIMIT:
                    held.append(file)
    out = {}
    for path, field in fields.items():
        base = path.split("/", 1)[0]
        if path.endswith("/[present]"):
            varies = field.files < totals[base]
        elif base in ("tuning",):
            varies = True  # one file holds the constants: nothing to vary against
        else:
            varies = field.distinct > 1 or path.endswith("/[used]")
        if varies:
            out[path] = field
    return dict(sorted(out.items()))


# ---------------------------------------------------------------------------
# Which fields the runtime names
# ---------------------------------------------------------------------------

_PATH_ARRAY = re.compile(r'\[\s*((?:"[A-Za-z0-9_$]+"\s*,\s*)+"[A-Za-z0-9_$]+"\s*,?)\s*\]')
_WORD = re.compile(r'"([A-Za-z0-9_$]+)"')


class Readers:
    """Text evidence that a runtime file which opens blueprints names a field.

    The evidence is a key path written out in one array, or the field's own key, in a
    file that also names every table on the way down to it.
    """

    def __init__(self, source, blind=()):
        """`blind` names functions whose text is no evidence: checks and keyword lists."""
        self.arrays = {}
        self.files = []
        self.words = {}
        self.literals = {}
        self.copies = {}
        self.field_names = set()  # keys of ordinary fields, filled in by update()
        for file in source:
            if not file.reads_blueprints:
                continue
            code = source.without(file, blind) if any(name in file.code for name in blind) else file.code
            literals = {body for _, _, body in tokens(code) if body is not None}
            self.files.append(file)
            self.literals[file.name] = literals
            # A key may stand alone, inside a joined path such as "a/b", or as "action\\\\x.lua".
            self.words[file.name] = {word.removesuffix(".lua")
                                     for text in literals for word in re.split(r"[\\/]+", text)}
            for words in self._paths(code):
                self.arrays.setdefault(words[-2:], []).append((words, file))
        # A test that opens a field usually compares it with a value typed into the code.
        for file in source.test_files:
            for words in self._paths(file.raw):
                self.copies.setdefault(words[-2:], []).append((words, file))

    @staticmethod
    def _paths(code):
        for match in _PATH_ARRAY.finditer(code):
            yield tuple(_WORD.findall(match.group(1)))

    @staticmethod
    def _keys(path):
        parts = [part for part in path.split("/")[1:] if part != "*" and not part.startswith("[")]
        return [re.sub(r"_\*$", "", part) for part in parts]

    def _by_array(self, keys, table, complete=True):
        for words, file in table.get(tuple(keys[-2:]), ()):
            size = min(len(words), len(keys))
            if tuple(keys[-size:]) == words[-size:]:
                known = self.words.get(file.name, ())
                if not complete or all(key in known for key in keys[:-size]):
                    return file.name
        return None

    def names_block(self, name):
        """The first file that names an action, requirement or modifier type, or None."""
        for file in self.files:
            for text in self.literals[file.name]:
                if text.endswith((name + ".lua", "\\" + name)) and re.split(r"[\\/]+", text)[-1].removesuffix(".lua") == name:
                    return file.name
                if text == name and name not in self.field_names:
                    return file.name  # a bare word that is also a field says nothing
        return None

    def copied(self, path):
        """A test that compares the field with a hand-typed copy, or None."""
        keys = self._keys(path)
        return self._by_array(keys, self.copies, complete=False) if len(keys) > 1 else None

    def find(self, path):
        """The first runtime file with evidence, or None."""
        keys = self._keys(path)
        if not keys or path.endswith("/[present]"):
            return None
        found = self._by_array(keys, self.arrays)
        if found:
            return found
        if path.endswith("/[used]"):
            return self.names_block(keys[-1])
        if len(keys) > 2 and keys[-2] in (keys[-1] + "s", keys[-1][:-1] + "ies", keys[-1] + "_list"):
            keys = keys[:-1]  # a list read whole
        if len(keys) < 2:
            return None
        for file in self.files:
            if self.words[file.name].issuperset(keys):
                return file.name
        return None


# ---------------------------------------------------------------------------
# Rules
# ---------------------------------------------------------------------------


def load_rules(name):
    with open(RULES / name, "rb") as handle:
        return tomllib.load(handle)


class Classifier:
    def __init__(self, source):
        self.rules = load_rules("ledger.toml")["rule"]
        self.clusters = load_rules("clusters.toml")["cluster"]
        self.readers = Readers(source, load_rules("structure.toml")["evidence"]["not_readers"])
        self.used = Counter()
        for rule in self.rules:
            if rule["disposition"] not in DISPOSITIONS:
                raise ValueError(f"unknown disposition {rule['disposition']}")
            if rule["disposition"] == "ignored" and not rule.get("reason"):
                raise ValueError(f"ignored without a reason: {rule['match']}")
            cluster = rule.get("cluster")
            if cluster and cluster not in self.clusters:
                raise ValueError(f"ledger rule names an unknown cluster: {cluster}")

    def rule_for(self, path):
        for index, rule in enumerate(self.rules):
            patterns = rule["match"]
            for pattern in [patterns] if isinstance(patterns, str) else patterns:
                if fnmatchcase(path, pattern):
                    self.used[index] += 1
                    return rule
        return None

    def classify(self, path):
        rule = self.rule_for(path)
        if rule and rule.get("final", rule["disposition"] == "ignored"):
            return self._entry(rule)
        reader = self.readers.find(path)
        head, _, leaf = path.rpartition("/")
        if not reader and leaf in BANDS:
            # One helper reads all three range bands of a value.
            reader = next(filter(None, (self.readers.find(f"{head}/{band}") for band in BANDS)), None)
        if reader:
            return {"disposition": "candidate_consumed", "reader": reader}
        entry = self._entry(rule) if rule else {"disposition": "undecided"}
        test = self.readers.copied(path)
        if test and entry["disposition"] != "ignored":
            entry["test"] = test
        return entry

    @staticmethod
    def _entry(rule):
        entry = {"disposition": rule["disposition"]}
        for key in ("cluster", "reason", "table", "reader"):
            if rule.get(key):
                entry[key] = rule[key]
        return entry


# ---------------------------------------------------------------------------
# File
# ---------------------------------------------------------------------------

HEADER = """\
# Field ledger: every retail field that varies between blueprints a multiplayer match can
# reach, and what POZ2 does with it. Paths and dispositions only: never a retail value.
#
# Generated by `python3 tools/parity-engine/parity_audit.py ledger --write` from the rules in
# parity/rules/ledger.toml. To settle a field by hand, set its disposition here and add
# `by = "hand"` with a reason; the generator keeps such lines as they are.
#
# A path starts with the archive section. `*` is a list member, `[present]` is whether the
# extension exists, `[used]` is whether the building block occurs. Sections that start with
# `@` are building blocks (actions, requirements, modifiers) wherever they occur.
"""


def load(path=LEDGER):
    """Ledger as path -> entry."""
    if not path.is_file():
        return {}
    with open(path, "rb") as handle:
        data = tomllib.load(handle)
    return {f"{section}/{name}": entry
            for section, entries in data.items() for name, entry in entries.items()}


def _quote(text):
    return '"' + str(text).replace("\\", "\\\\").replace('"', '\\"') + '"'


def dump(entries):
    lines = [HEADER]
    section = None
    for path in sorted(entries):
        base, name = path.split("/", 1)
        if base != section:
            lines.append(f"\n[{_quote(base) if not base.isidentifier() else base}]")
            section = base
        body = ", ".join(f"{key} = {_quote(value)}" for key, value in entries[path].items())
        lines.append(f"{_quote(name)} = {{ {body} }}")
    return "\n".join(lines) + "\n"


def update(fields, classifier, previous):
    """(new ledger, notes). Lines settled by hand or by access tracing stay; the rest follow the rules."""
    entries = {}
    notes = {"new": [], "gone": [], "lost_reader": [], "changed": []}
    classifier.readers.field_names = {part for path in fields if not path.startswith("@") for part in path.split("/")[1:]}
    judged = {path: classifier.classify(path) for path in fields}
    for path, entry in judged.items():
        # Whoever reads a field of an extension also sees whether the extension is there.
        if path.endswith("/[present]") and entry["disposition"] not in READ + ("ignored",):
            prefix = path.removesuffix("[present]")
            reader = next((other.get("reader") or other.get("table") for name, other in judged.items()
                           if name.startswith(prefix) and other["disposition"] in READ), None)
            if reader:
                judged[path] = {"disposition": "candidate_consumed", "reader": reader}
    for path in fields:
        old = previous.get(path)
        if old and old.get("by") in ("hand", "trace"):
            entries[path] = old
            continue
        entry = entries[path] = judged[path]
        if old is None:
            notes["new"].append(path)
        elif old["disposition"] in READ and entry["disposition"] not in READ:
            notes["lost_reader"].append(path)
        elif old != entry:
            notes["changed"].append(path)
    notes["gone"] = sorted(set(previous) - set(entries))
    return entries, notes
