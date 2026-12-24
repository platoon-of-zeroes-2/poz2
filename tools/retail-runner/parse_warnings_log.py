#!/usr/bin/env python3
"""Pull POZ2 retail-audit records out of a Company of Heroes 2 warnings.log.

The SCAR script prints one JSON object per line, marked POZ2_AUDIT_JSON:.
This tool writes those records to retail_runtime.json and, unless --no-compare
is set, checks them against the retail-truth squad list and an optional
POZ2 height probe.
"""

import argparse
import json
import os
import re
import sys
import tempfile
from datetime import datetime
from pathlib import Path

PREFIX = "POZ2_AUDIT_JSON:"
SHOT_PREFIX = "POZ2_SHOT_READY:"
SCHEMA = "opencoh2.retail-runtime.v1"
RESEARCH_DIR = Path(
    os.environ.get("POZ2_RESEARCH_DIR") or Path.home() / "data-home" / "ai-data"
)
DEFAULT_OUT = RESEARCH_DIR / "opencoh2-captures/retail/retail_runtime.json"
DEFAULT_TRUTH = RESEARCH_DIR / "opencoh2-decompile/retail-truth-all-factions.json"
APP_ID = "231430"
HEIGHT_TOLERANCE_M = 0.01
FACTIONS = ("soviet", "german", "aef", "west_german", "british", "all")
LOG_TAILS = (
    "pfx/drive_c/users/steamuser/Documents/My Games/Company of Heroes 2/warnings.log",
    "pfx/drive_c/users/steamuser/My Documents/My Games/Company of Heroes 2/warnings.log",
)
FIELD_COMMANDO = "commando_squad_mp"
BUILDING_COMMANDO = "infiltration_commando_squad_mp"


def library_roots():
    homes = [
        Path.home() / ".local/share/Steam",
        Path.home() / ".steam/steam",
        Path.home() / ".steam/debian-installation",
        Path.home() / ".steam/root",
        Path("/mnt/games/SteamLibrary"),
    ]
    roots = []
    seen = set()

    def add(path):
        try:
            resolved = path.expanduser()
        except (OSError, RuntimeError):
            return
        key = str(resolved)
        if key in seen:
            return
        seen.add(key)
        roots.append(resolved)

    for home in homes:
        add(home)
    for home in list(roots):
        vdf = home / "steamapps/libraryfolders.vdf"
        if not vdf.is_file():
            continue
        try:
            text = vdf.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        for match in re.finditer(r'"path"\s+"([^"]+)"', text):
            raw = match.group(1).replace("\\\\", "\\")
            add(Path(raw))
    return roots


def candidate_logs():
    found = []
    seen = set()
    for root in library_roots():
        for tail in LOG_TAILS:
            path = root / "steamapps/compatdata" / APP_ID / tail
            key = str(path)
            if key in seen:
                continue
            seen.add(key)
            if path.is_file():
                found.append(path)
    found.sort(key=lambda path: path.stat().st_mtime, reverse=True)
    return found


def default_truth_path():
    if DEFAULT_TRUTH.is_file():
        return DEFAULT_TRUTH
    here = Path(__file__).resolve()
    repo = here.parents[2]
    fallbacks = [
        repo / "crates/poz2-cli/retail-truth-all-factions.json",
        repo.parent / "retail-truth-all-factions.json",
    ]
    for path in fallbacks:
        if path.is_file():
            return path
    return DEFAULT_TRUTH


def parse_payload(text):
    decoder = json.JSONDecoder()
    try:
        value, _end = decoder.raw_decode(text.lstrip())
    except json.JSONDecodeError as exc:
        return None, "invalid JSON (%s)" % exc.msg
    if not isinstance(value, dict):
        return None, "record is not a JSON object"
    return value, None


def extract_text(text):
    records = []
    errors = []
    shots = []
    for number, line in enumerate(text.splitlines(), start=1):
        shot_at = line.find(SHOT_PREFIX)
        if shot_at >= 0:
            name = line[shot_at + len(SHOT_PREFIX) :].strip().split()
            if name:
                shots.append(name[0].strip())
        at = line.find(PREFIX)
        if at < 0:
            continue
        payload, error = parse_payload(line[at + len(PREFIX) :])
        if error is not None:
            errors.append({"line": number, "error": error})
            continue
        payload["_line"] = number
        records.append(payload)
    return records, errors, shots


def extract_path(path):
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        raise SystemExit("Could not read %s: %s" % (path, exc))
    return extract_text(text)


def phase_groups(records):
    groups = {}
    for record in records:
        phase = record.get("phase")
        if not isinstance(phase, str) or not phase:
            phase = "unknown"
        groups.setdefault(phase, []).append(record)
    return groups


def index_truth(truth):
    factions = {}
    if not isinstance(truth, dict):
        return factions
    for faction in truth.get("factions") or []:
        if not isinstance(faction, dict):
            continue
        code = faction.get("code")
        if not isinstance(code, str):
            continue
        stems = {}
        for squad in faction.get("squads") or []:
            if isinstance(squad, dict) and isinstance(squad.get("stem"), str):
                stems[squad["stem"]] = squad
        factions[code] = stems
    return factions


def popcap_of(squad):
    cost = squad.get("cost") if isinstance(squad, dict) else None
    if not isinstance(cost, dict):
        return None
    value = cost.get("popcap")
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value)
    return None


def as_float(value):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value)


def height_key(record):
    x = as_float(record.get("x"))
    z = as_float(record.get("z"))
    if x is None or z is None:
        return None
    return (round(x, 3), round(z, 3))


def collect_heights(document):
    found = []
    if not isinstance(document, dict):
        return found
    lists = []
    records = document.get("records")
    if isinstance(records, list):
        lists.append(records)
    extra = document.get("heights")
    if isinstance(extra, list):
        lists.append(extra)
    for items in lists:
        for item in items:
            if not isinstance(item, dict):
                continue
            phase = item.get("phase")
            if phase not in (None, "height", "heights"):
                continue
            y = item.get("y")
            if y is None:
                y = item.get("height")
            if height_key(item) is None or as_float(y) is None:
                continue
            found.append(item)
    return found


def height_y(record):
    y = record.get("y")
    if y is None:
        y = record.get("height")
    return as_float(y)


def faction_wanted(record, faction):
    if faction in (None, "", "all"):
        return True
    recorded = record.get("faction")
    if recorded in (None, ""):
        return True
    return recorded == faction


def compare_documents(records, truth, poz2, faction):
    notes = []
    report = {
        "faction": faction or "all",
        "height_tolerance_m": HEIGHT_TOLERANCE_M,
        "heights": [],
        "height_match_count": 0,
        "height_mismatch_count": 0,
        "squads": [],
        "model_mismatch_count": 0,
        "missing_from_truth_count": 0,
        "commando": None,
        "notes": notes,
    }
    stems = index_truth(truth) if isinstance(truth, dict) else {}
    if not stems:
        notes.append("Retail truth JSON was not loaded, so squad popcaps were not checked.")
    by_code_count = {code: len(items) for code, items in stems.items()}
    report["truth_squad_counts"] = by_code_count

    seen_spawn = {}
    commando_models = {}
    for record in records:
        if record.get("phase") != "spawn" or record.get("kind") not in (None, "squad"):
            continue
        if not faction_wanted(record, faction):
            continue
        blueprint = record.get("blueprint")
        if not isinstance(blueprint, str):
            continue
        code = record.get("faction")
        if not isinstance(code, str):
            code = faction if faction not in (None, "", "all") else None
        models = as_float(record.get("models"))
        entry = {
            "faction": code,
            "blueprint": blueprint,
            "models": models,
            "status": record.get("status"),
        }
        squad = None
        if code in stems:
            squad = stems[code].get(blueprint)
        elif code is None:
            for faction_stems in stems.values():
                if blueprint in faction_stems:
                    squad = faction_stems[blueprint]
                    break
        if squad is None and stems:
            entry["in_truth"] = False
            report["missing_from_truth_count"] += 1
        elif squad is not None:
            entry["in_truth"] = True
            expected = popcap_of(squad)
            entry["popcap"] = expected
            # A one-model vehicle can cost more than one population. Compare
            # popcap to the live model count for squads that actually field
            # more than one soldier.
            if (
                models is not None
                and expected is not None
                and models != 1
                and abs(models - expected) > 0.01
            ):
                entry["model_mismatch"] = True
                report["model_mismatch_count"] += 1
            else:
                entry["model_mismatch"] = False
        report["squads"].append(entry)
        if blueprint in (FIELD_COMMANDO, BUILDING_COMMANDO) and models is not None:
            commando_models.setdefault(blueprint, models)
        seen_spawn[blueprint] = entry

    if FIELD_COMMANDO in commando_models or BUILDING_COMMANDO in commando_models:
        field_models = commando_models.get(FIELD_COMMANDO)
        building_models = commando_models.get(BUILDING_COMMANDO)
        field_pop = (seen_spawn.get(FIELD_COMMANDO) or {}).get("popcap")
        building_pop = (seen_spawn.get(BUILDING_COMMANDO) or {}).get("popcap")
        report["commando"] = {
            "field_blueprint": FIELD_COMMANDO,
            "field_models": field_models,
            "field_popcap": field_pop,
            "building_blueprint": BUILDING_COMMANDO,
            "building_models": building_models,
            "building_popcap": building_pop,
            "live_field_matches_popcap": field_pop is None
            or field_models is None
            or abs(field_models - field_pop) <= 0.01,
            "live_building_matches_popcap": building_pop is None
            or building_models is None
            or abs(building_models - building_pop) <= 0.01,
        }
        notes.append(
            "Commando check: %s is the field section and %s is the ambient-building spawn."
            % (FIELD_COMMANDO, BUILDING_COMMANDO)
        )

    retail_heights = [
        record
        for record in records
        if record.get("phase") in ("height", "heights") and height_key(record) and height_y(record) is not None
    ]
    other_heights = collect_heights(poz2) if isinstance(poz2, dict) else []
    if not other_heights:
        notes.append(
            "No POZ2 height probe was provided. Pass --poz2 with a JSON file of {x, z, y} samples."
        )
    else:
        other_by_key = {}
        for item in other_heights:
            key = height_key(item)
            if key is not None:
                other_by_key[key] = item
        for item in retail_heights:
            key = height_key(item)
            retail_y = height_y(item)
            other = other_by_key.get(key)
            row = {"x": key[0], "z": key[1], "retail_y": retail_y}
            if other is None:
                row["status"] = "retail_only"
            else:
                other_y = height_y(other)
                delta = None if other_y is None else other_y - retail_y
                row["poz2_y"] = other_y
                row["delta_m"] = None if delta is None else round(delta, 4)
                if delta is None or abs(delta) > HEIGHT_TOLERANCE_M:
                    row["status"] = "mismatch"
                    report["height_mismatch_count"] += 1
                else:
                    row["status"] = "match"
                    report["height_match_count"] += 1
            report["heights"].append(row)
        if not retail_heights:
            notes.append("The audit log has no World_GetHeightAt samples to compare.")
    return report


def build_document(log_path, records, errors, shots, comparison):
    public_records = []
    for record in records:
        item = dict(record)
        item.pop("_line", None)
        public_records.append(item)
    return {
        "schema": SCHEMA,
        "source_log": None if log_path is None else str(log_path),
        "extracted_at": datetime.now().astimezone().isoformat(timespec="seconds"),
        "record_count": len(public_records),
        "error_count": len(errors),
        "errors": errors,
        "shots_ready": shots,
        "phases": phase_groups(public_records),
        "records": public_records,
        "comparison": comparison,
    }


def load_json(path, label):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except OSError as exc:
        print("Could not read %s %s: %s" % (label, path, exc), file=sys.stderr)
        return None
    except json.JSONDecodeError as exc:
        print("%s is not valid JSON (%s): %s" % (label, path, exc), file=sys.stderr)
        return None


def write_document(path, document):
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    except OSError as exc:
        raise SystemExit("Could not write %s: %s" % (path, exc))


def print_summary(document, out_path):
    comparison = document.get("comparison") or {}
    print("Wrote %s" % out_path)
    print(
        "Records: %d. Parse errors: %d. Shot markers: %d."
        % (document["record_count"], document["error_count"], len(document["shots_ready"]))
    )
    if comparison.get("skipped"):
        print("Comparison skipped.")
        return
    print(
        "Heights matched: %s. Height mismatches: %s. Model mismatches: %s. Spawned stems missing from truth: %s."
        % (
            comparison.get("height_match_count", 0),
            comparison.get("height_mismatch_count", 0),
            comparison.get("model_mismatch_count", 0),
            comparison.get("missing_from_truth_count", 0),
        )
    )
    commando = comparison.get("commando")
    if isinstance(commando, dict):
        print(
            "Commandos: field %s models, building spawn %s models."
            % (commando.get("field_models"), commando.get("building_models"))
        )
    for note in comparison.get("notes") or []:
        print(note)


def run_extract(log_path, out_path, truth_path, poz2_path, faction, compare):
    records, errors, shots = extract_path(log_path)
    truth = None
    poz2 = None
    if compare:
        if truth_path is not None and truth_path.is_file():
            truth = load_json(truth_path, "retail truth")
        elif truth_path is not None:
            print("Retail truth not found: %s" % truth_path, file=sys.stderr)
        if poz2_path is not None:
            if poz2_path.is_file():
                poz2 = load_json(poz2_path, "POZ2 probe")
            else:
                print("POZ2 probe not found: %s" % poz2_path, file=sys.stderr)
        comparison = compare_documents(records, truth, poz2, faction)
        if truth_path is not None:
            comparison["truth_path"] = str(truth_path)
        if poz2_path is not None:
            comparison["poz2_path"] = str(poz2_path)
    else:
        comparison = {"skipped": True}
    document = build_document(log_path, records, errors, shots, comparison)
    write_document(out_path, document)
    print_summary(document, out_path)
    return 0


def assert_true(condition, message):
    if not condition:
        raise SystemExit("self-test failed: %s" % message)


def self_test():
    sample = "\n".join(
        [
            "12:00:00.000 noise before the audit",
            '12:00:01.000 POZ2_AUDIT_JSON:{"phase":"height","x":0,"z":0,"y":10}',
            'POZ2_AUDIT_JSON:{"phase":"height","x":70,"z":-70,"y":4}',
            'POZ2_AUDIT_JSON:{"phase":"spawn","kind":"squad","faction":"british","blueprint":"tommy_squad_mp","models":6,"weapons":["lee_enfield"]}',
            'POZ2_AUDIT_JSON:{"phase":"spawn","kind":"squad","faction":"british","blueprint":"commando_squad_mp","models":5}',
            'POZ2_AUDIT_JSON:{"phase":"spawn","kind":"squad","faction":"british","blueprint":"infiltration_commando_squad_mp","models":3}',
            "POZ2_SHOT_READY:audit_07_commando.png",
            "POZ2_AUDIT_JSON:{this is not json",
            'trail POZ2_AUDIT_JSON:{"phase":"done"} extra',
        ]
    )
    records, errors, shots = extract_text(sample)
    assert_true(len(records) == 6, "expected 6 records, got %d" % len(records))
    assert_true(len(errors) == 1, "expected 1 parse error, got %d" % len(errors))
    assert_true(shots == ["audit_07_commando.png"], "shot marker was not kept")
    assert_true(records[0]["y"] == 10, "height sample was not parsed")
    assert_true(records[-1]["phase"] == "done", "trailing JSON was not parsed")

    truth = {
        "schema": "opencoh2.retail-truth.v1",
        "factions": [
            {
                "code": "british",
                "squads": [
                    {"stem": "commando_squad_mp", "cost": {"popcap": 5}},
                    {"stem": "infiltration_commando_squad_mp", "cost": {"popcap": 3}},
                    {"stem": "tommy_squad_mp", "cost": {"popcap": 4}},
                ],
            }
        ],
    }
    poz2 = {
        "records": [
            {"phase": "height", "x": 0, "z": 0, "y": 10.005},
            {"phase": "height", "x": 70, "z": -70, "y": 3},
        ]
    }
    comparison = compare_documents(records, truth, poz2, "british")
    assert_true(comparison["height_match_count"] == 1, "expected one height match")
    assert_true(comparison["height_mismatch_count"] == 1, "expected one height mismatch")
    assert_true(comparison["model_mismatch_count"] == 1, "tommy popcap mismatch was not flagged")
    commando = comparison["commando"]
    assert_true(commando["field_models"] == 5, "field commando count")
    assert_true(commando["building_models"] == 3, "building commando count")
    assert_true(commando["live_field_matches_popcap"] is True, "field commando vs popcap")
    assert_true(
        commando["live_building_matches_popcap"] is True,
        "building commando vs popcap",
    )

    document = build_document(Path("/tmp/poz2-audit-self-test.log"), records, errors, shots, comparison)
    with tempfile.TemporaryDirectory(prefix="poz2-audit-") as folder:
        out_path = Path(folder) / "retail_runtime.json"
        write_document(out_path, document)
        loaded = json.loads(out_path.read_text(encoding="utf-8"))
    assert_true(loaded["schema"] == SCHEMA, "schema")
    assert_true(loaded["record_count"] == 6, "record_count")
    assert_true(loaded["error_count"] == 1, "error_count")
    assert_true(loaded["phases"]["height"][0]["y"] == 10, "grouped height")
    assert_true(loaded["records"][0].get("_line") is None, "line numbers leaked into the output")
    print("self-test ok")
    print("Parsed %d synthetic records, 1 deliberate bad line, and the height and commando checks." % len(records))
    return 0


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, default=None, help="warnings.log to read")
    parser.add_argument("--out", type=Path, default=None, help="retail_runtime.json path")
    parser.add_argument("--truth", type=Path, default=None, help="retail-truth-all-factions.json")
    parser.add_argument(
        "--poz2",
        type=Path,
        default=None,
        help="POZ2 JSON with the same World_GetHeightAt samples",
    )
    parser.add_argument("--faction", choices=FACTIONS, default=None)
    parser.add_argument(
        "--no-compare",
        action="store_true",
        help="write the records without the truth or height comparison",
    )
    parser.add_argument(
        "--find-log",
        action="store_true",
        help="print the Proton warnings.log path and exit",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="parse a synthetic log and check the JSON output",
    )
    return parser.parse_args(argv)


def main(argv):
    args = parse_args(argv)
    if args.self_test and args.find_log:
        print("Use either --self-test or --find-log.", file=sys.stderr)
        return 2
    if args.self_test:
        return self_test()
    if args.find_log:
        found = candidate_logs()
        if not found:
            print("warnings.log not found under the Steam library compatdata folders.", file=sys.stderr)
            return 1
        print(found[0])
        return 0
    log_path = args.log.expanduser() if args.log is not None else None
    if log_path is None:
        found = candidate_logs()
        if not found:
            print("warnings.log not found. Pass --log, or start Company of Heroes 2 once.", file=sys.stderr)
            return 1
        log_path = found[0]
    elif not log_path.is_file():
        print("Log not found: %s" % log_path, file=sys.stderr)
        return 1
    out_path = args.out.expanduser() if args.out is not None else DEFAULT_OUT
    truth_path = args.truth.expanduser() if args.truth is not None else default_truth_path()
    poz2_path = args.poz2.expanduser() if args.poz2 is not None else None
    return run_extract(
        log_path.resolve(),
        out_path,
        truth_path,
        poz2_path,
        args.faction,
        not args.no_compare,
    )


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
