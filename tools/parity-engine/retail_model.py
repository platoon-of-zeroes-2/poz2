"""Retail side of the parity engine: archive, blueprint and string readers.

Reads the player's own Company of Heroes 2 install and nothing else. The parsed
blueprints and the key-name dictionary are cached outside git, because they hold
retail values.

Layouts follow crates/poz2-vfs/src/sga.rs (archive), crates/poz2-rgd/src/lib.rs
(blueprint) and crates/poz2-rgd/src/ucs.rs (strings).
"""

import hashlib
import marshal
import os
import re
import struct
import sys
import zlib
from pathlib import Path

CACHE_VERSION = 5
MASK = 0xFFFFFFFF
REPO = Path(__file__).resolve().parents[2]


# ---------------------------------------------------------------------------
# Where things are
# ---------------------------------------------------------------------------


class RetailMissing(RuntimeError):
    """The local Company of Heroes 2 install could not be found or read."""


def output_dir():
    """Report and cache root, always outside git."""
    base = os.environ.get("POZ2_PARITY_DIR")
    path = Path(base).expanduser() if base else Path.home() / "data-home/ai-data/poz2-parity"
    resolved = path.resolve()
    if resolved == REPO or REPO in resolved.parents:
        raise RuntimeError(
            "the parity output folder holds retail values and must not be inside the repository; "
            "set POZ2_PARITY_DIR to a folder outside it"
        )
    return resolved


def find_coh2_dir():
    """COH2_DIR, else every Steam library on this machine."""
    override = os.environ.get("COH2_DIR")
    if override:
        path = Path(override).expanduser()
        if (path / "CoH2/Archives/AttribArchive.sga").is_file():
            return path
        raise RetailMissing(f"COH2_DIR is set but {path} holds no CoH2/Archives/AttribArchive.sga")
    home = Path.home()
    roots = [
        home / ".local/share/Steam",
        home / ".steam/steam",
        home / ".steam/debian-installation",
        Path("/mnt/games/SteamLibrary"),
    ]
    for root in list(roots):
        vdf = root / "steamapps/libraryfolders.vdf"
        try:
            text = vdf.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        roots.extend(Path(p.replace("\\\\", "/")) for p in re.findall(r'"path"\s+"([^"]+)"', text))
    for root in roots:
        path = root / "steamapps/common/Company of Heroes 2"
        if (path / "CoH2/Archives/AttribArchive.sga").is_file():
            return path
    raise RetailMissing("Company of Heroes 2 was not found in any Steam library; set COH2_DIR")


# ---------------------------------------------------------------------------
# File formats
# ---------------------------------------------------------------------------


def lookup2(data, init=0):
    """Bob Jenkins' lookup2, the hash behind every blueprint key."""
    a = b = 0x9E3779B9
    c = init
    size = len(data)
    pos = 0
    while True:
        last = size - pos < 12
        if last:
            tail = data[pos:]
            c = (c + size) & MASK
            a = (a + int.from_bytes(tail[0:4], "little")) & MASK
            b = (b + int.from_bytes(tail[4:8], "little")) & MASK
            c = (c + (int.from_bytes(tail[8:11], "little") << 8)) & MASK
        else:
            x, y, z = struct.unpack_from("<III", data, pos)
            a = (a + x) & MASK
            b = (b + y) & MASK
            c = (c + z) & MASK
            pos += 12
        a = ((a - b - c) & MASK) ^ (c >> 13)
        b = ((b - c - a) & MASK) ^ ((a << 8) & MASK)
        c = ((c - a - b) & MASK) ^ (b >> 13)
        a = ((a - b - c) & MASK) ^ (c >> 12)
        b = ((b - c - a) & MASK) ^ ((a << 16) & MASK)
        c = ((c - a - b) & MASK) ^ (b >> 5)
        a = ((a - b - c) & MASK) ^ (c >> 3)
        b = ((b - c - a) & MASK) ^ ((a << 10) & MASK)
        c = ((c - a - b) & MASK) ^ (b >> 15)
        if last:
            return c


class Sga:
    """Version 7 archive reader."""

    def __init__(self, path):
        self.path = Path(path)
        self.handle = open(path, "rb")
        header = self.handle.read(0x98)
        if header[:8] != b"_ARCHIVE" or struct.unpack_from("<I", header, 8)[0] != 7:
            raise RetailMissing(f"{path} is not a version 7 archive")
        toc_size, self.data_offset = struct.unpack_from("<II", header, 140)
        toc = self.handle.read(toc_size)
        _, _, folders, folder_count, files, file_count, strings = struct.unpack_from("<7I", toc, 0)

        def text(offset):
            start = strings + offset
            return toc[start : toc.index(b"\0", start)].decode("latin1")

        owner = [""] * file_count
        for index in range(folder_count):
            name, _, _, first, end = struct.unpack_from("<5I", toc, folders + index * 20)
            for k in range(first, min(end, file_count)):
                owner[k] = text(name)
        self.files = {}
        for index in range(file_count):
            base = files + index * 30
            name, offset, packed, _, _ = struct.unpack_from("<5I", toc, base)
            path_name = f"{owner[index]}/{text(name)}".replace("\\", "/").lower()
            self.files[path_name] = (offset, packed, toc[base + 21])

    def read(self, name):
        offset, packed, storage = self.files[name]
        self.handle.seek(self.data_offset + offset)
        raw = self.handle.read(packed)
        return raw if storage == 0 else zlib.decompress(raw)


def parse_table(buf, offset, names):
    """One blueprint table as a tuple of (key, value); nested tables nest."""
    count = struct.unpack_from("<I", buf, offset)[0]
    entries = offset + 4
    data = entries + count * 12
    out = []
    for index in range(count):
        key, kind, rel = struct.unpack_from("<III", buf, entries + index * 12)
        at = data + rel
        if kind == 0:
            value = struct.unpack_from("<f", buf, at)[0]
        elif kind == 1:
            value = struct.unpack_from("<i", buf, at)[0]
        elif kind == 2:
            value = bool(buf[at])
        elif kind == 3:
            value = buf[at : buf.index(b"\0", at)].decode("latin1")
        elif kind == 4:
            end = at
            while buf[end : end + 2] not in (b"\0\0", b""):
                end += 2
            value = buf[at:end].decode("utf-16-le", "replace")
        elif kind in (100, 101):
            value = parse_table(buf, at, names)
        else:
            value = None
        out.append((names.get(key) or f"0x{key:08x}", value))
    return tuple(out)


def parse_rgd(blob, names):
    """The root table of a blueprint file, or None for an empty one."""
    at = blob.find(b"DATAAEGD")
    if at < 0:
        return None
    _, size, name_len = struct.unpack_from("<III", blob, at + 8)
    header = struct.unpack_from("<I", blob, 28)[0]
    start = at + header + name_len
    chunk = blob[start : start + size]
    crc, length = struct.unpack_from("<II", chunk, 0)
    if zlib.crc32(chunk[8 : 8 + length]) != crc:
        raise ValueError("blueprint checksum mismatch")
    return parse_table(chunk, 8, names)


def parse_ucs(path):
    """String id to text."""
    text = Path(path).read_bytes().decode("utf-16", "replace")
    out = {}
    for line in text.splitlines():
        key, tab, value = line.partition("\t")
        if tab and key.strip().isdigit():
            out[int(key)] = value.rstrip("\r")
    return out


# ---------------------------------------------------------------------------
# Tree helpers
# ---------------------------------------------------------------------------


def is_table(value):
    return isinstance(value, tuple)


def get(table, *path):
    """First value at a key path, or None."""
    node = table
    for key in path:
        if not isinstance(node, tuple):
            return None
        for name, value in node:
            if name == key:
                node = value
                break
        else:
            return None
    return node


def children(table, key=None):
    """Values of a table, optionally only those stored under one key."""
    if not isinstance(table, tuple):
        return []
    return [value for name, value in table if key is None or name == key]


def walk(table, prefix=()):
    """Every scalar as (path tuple, value)."""
    for key, value in table or ():
        path = prefix + (key,)
        if isinstance(value, tuple):
            yield from walk(value, path)
        else:
            yield path, value


def refs(table, prefix=()):
    """Every typed building block as (path, lower-case $REF, table)."""
    if not isinstance(table, tuple):
        return
    ref = get(table, "$REF")
    if isinstance(ref, str) and ref:
        yield prefix, ref.lower().replace("/", "\\"), table
    for key, value in table:
        if isinstance(value, tuple):
            yield from refs(value, prefix + (key,))


def stem_of(name):
    """Blueprint reference or path to its lower-case stem."""
    if not isinstance(name, str):
        return ""
    tail = name.replace("\\", "/").rsplit("/", 1)[-1].lower()
    return tail[:-4] if tail.endswith(".rgd") else tail


def number(value):
    """Short, stable text for a retail number."""
    if isinstance(value, float):
        return f"{value:.6g}"
    return str(value)


_INDEX = re.compile(r"^(?:0x[0-9a-f]{8}|\d+)$")


def normal_key(key):
    """List members share one name, so a path names a field and not an index."""
    if _INDEX.match(key):
        return "*"
    match = re.match(r"^(.*?)_?\d+$", key)
    if match and match.group(1) in _NUMBERED:
        return match.group(1) + "_*"
    return key


_NUMBERED = {
    "hardpoint", "weapon", "action", "requirement", "requirements", "modifier", "ability",
    "upgrade", "veterancy_rank", "rank", "slot_item", "unit_type", "critical", "state",
    "unit", "entity", "squad", "marker", "part", "animator", "item",
}


# ---------------------------------------------------------------------------
# Model
# ---------------------------------------------------------------------------

_IDENT = re.compile(rb"[A-Za-z_$][A-Za-z0-9_$]{1,63}")
_LITERAL = re.compile(r'"([A-Za-z_$][A-Za-z0-9_$]{1,63})"')


def _stamp(paths):
    parts = [str(CACHE_VERSION)]
    for path in paths:
        stat = os.stat(path)
        parts.append(f"{Path(path).name}:{stat.st_size}:{int(stat.st_mtime)}")
    return "|".join(parts)


def _write_cache(path, payload):
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_suffix(f".{os.getpid()}.tmp")
    with open(temp, "wb") as handle:
        marshal.dump(payload, handle)
    os.replace(temp, path)


def _read_cache(path, stamp):
    try:
        with open(path, "rb") as handle:
            payload = marshal.load(handle)
    except (OSError, EOFError, ValueError, TypeError):
        return None
    if not isinstance(payload, dict) or payload.get("stamp") != stamp:
        return None
    return payload


class Retail:
    """All retail blueprints, lazily decoded from the cache."""

    CATEGORIES = (
        ("ebps_props", ("ebps/environment/", "ebps/gameplay/props/")),
        ("ebps_races", ("ebps/races/",)),
        ("ebps_gameplay", ("ebps/",)),
        ("sbps", ("sbps/",)),
        ("weapon", ("weapon/",)),
        ("abilities", ("abilities/",)),
        ("upgrade", ("upgrade/",)),
        ("slot_item", ("slot_item/",)),
        ("critical", ("critical/",)),
        ("aura", ("aura/",)),
        ("commander", ("commander/",)),
        ("commander_ability", ("commander_ability/",)),
        ("intel_bulletin", ("intel_bulletin/",)),
        ("army", ("army/",)),
        ("racebps", ("racebps/",)),
        ("tuning", ("tuning/",)),
    )

    def __init__(self, refresh=False, log=None):
        self.log = log or (lambda text: None)
        self.coh2 = find_coh2_dir()
        self.cache = output_dir() / "cache"
        archive = self.coh2 / "CoH2/Archives/AttribArchive.sga"
        exe = self.coh2 / "RelicCoH2.exe"
        ucs = self.coh2 / "CoH2/Locale/English/RelicCoH2.English.ucs"
        for path in (archive, exe, ucs):
            if not path.is_file():
                raise RetailMissing(f"missing retail file {path.name}")
        self.source_stamp = _stamp([archive, exe, ucs])
        self.build_id = hashlib.sha256(self.source_stamp.encode()).hexdigest()[:12]
        cache_file = self.cache / "attrib.marshal"
        payload = None if refresh else _read_cache(cache_file, self.source_stamp)
        self.from_cache = payload is not None
        if payload is None:
            payload = self._build(archive, exe, ucs)
            _write_cache(cache_file, payload)
        self._blobs = payload["records"]
        self.ucs = payload["ucs"]
        self.unresolved = payload["unresolved"]
        self.broken = payload["broken"]
        self._tables = {}
        self.category = {path: self._category(path) for path in self._blobs}
        self.by_stem = {}
        for path in sorted(self._blobs):
            kind = self.kind(path)
            self.by_stem.setdefault((kind, stem_of(path)), []).append(path)

    # -- building -----------------------------------------------------------

    def _build(self, archive, exe, ucs):
        self.log("reading key names from RelicCoH2.exe and the Rust sources")
        words = set(_IDENT.findall(exe.read_bytes()))
        for source in sorted((REPO / "crates").rglob("*.rs")):
            try:
                text = source.read_text(encoding="utf-8", errors="replace")
            except OSError:
                continue
            words.update(word.encode() for word in _LITERAL.findall(text))
        self.log("reading AttribArchive.sga")
        sga = Sga(archive)
        blobs = {}
        for name in sorted(sga.files):
            if name.endswith(".rgd"):
                blobs[name.split("attrib/", 1)[-1]] = sga.read(name)
        needed = set()
        for blob in blobs.values():
            _collect_hashes(blob, needed)
        # A repo or executable token wins only if its hash is really a key.
        names = {}
        for word in sorted(words, key=lambda w: (w != w.lower(), len(w), w)):
            value = lookup2(word)
            if value in needed and value not in names:
                names[value] = sys.intern(word.decode())
        for word in _derived_names(names.values()):
            hashed = lookup2(word.encode())
            if hashed in needed:
                names.setdefault(hashed, sys.intern(word))
        self.log(f"decoding {len(blobs)} blueprints")
        records = {}
        broken = []
        for name, blob in blobs.items():
            try:
                table = parse_rgd(blob, names)
            except (ValueError, struct.error, IndexError) as error:
                broken.append((name, str(error)))
                continue
            if table is not None:
                records[name] = marshal.dumps(table)
        return {
            "stamp": self.source_stamp,
            "records": records,
            "ucs": parse_ucs(ucs),
            "unresolved": sorted(value for value in needed if value not in names),
            "broken": broken,
        }

    # -- reading ------------------------------------------------------------

    @classmethod
    def _category(cls, path):
        for name, prefixes in cls.CATEGORIES:
            if path.startswith(prefixes):
                return name
        return path.split("/", 1)[0]

    @staticmethod
    def kind(path):
        """The archive folder a reference resolves in."""
        return path.split("/", 1)[0]

    def paths(self, prefix=""):
        return [path for path in self._blobs if path.startswith(prefix)]

    def __contains__(self, path):
        return path in self._blobs

    def __len__(self):
        return len(self._blobs)

    def table(self, path):
        found = self._tables.get(path)
        if found is None:
            found = self._tables[path] = marshal.loads(self._blobs[path])
        return found

    def resolve(self, kind, name):
        """Paths a blueprint reference names. The folder part, when given, must match."""
        if not isinstance(name, str) or not name:
            return []
        clean = name.replace("\\", "/").lower().strip("/")
        if clean.endswith(".rgd"):
            clean = clean[:-4]
        found = self.by_stem.get((kind, clean.rsplit("/", 1)[-1]), [])
        if "/" in clean:
            exact = [path for path in found if path[:-4].endswith(clean)]
            return exact or found
        return found

    def text(self, value):
        """UCS text for a string id stored as an int or as `$123`."""
        if isinstance(value, bool) or value is None:
            return None
        if isinstance(value, str):
            digits = value.lstrip("$").strip()
            if not digits.isdigit():
                return None
            value = int(digits)
        if isinstance(value, float):
            value = int(value)
        return self.ucs.get(value) if value > 0 else None


def _derived_names(known):
    """Keys no source spells out: numbered members and one-letter axes."""
    yield from "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
    yield from (str(value) for value in range(4000))
    stems = set()
    for word in known:
        stem = word.rstrip("0123456789")
        stems.add(stem.rstrip("_"))
    for stem in sorted(stems):
        for index in range(33):
            yield f"{stem}{index}"
            yield f"{stem}_{index}"
            yield f"{stem}_{index:02d}"


def _collect_hashes(blob, out):
    at = blob.find(b"DATAAEGD")
    if at < 0:
        return
    _, _, name_len = struct.unpack_from("<III", blob, at + 8)
    header = struct.unpack_from("<I", blob, 28)[0]
    stack = [at + header + name_len + 8]
    while stack:
        offset = stack.pop()
        count = struct.unpack_from("<I", blob, offset)[0]
        entries = offset + 4
        data = entries + count * 12
        for index in range(count):
            key, kind, rel = struct.unpack_from("<III", blob, entries + index * 12)
            out.add(key)
            if kind in (100, 101):
                stack.append(data + rel)
