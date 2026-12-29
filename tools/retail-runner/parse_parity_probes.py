#!/usr/bin/env python3
"""Turn the lines of scar_parity_probes.scar into a report.

The SCAR script prints POZ2_PARITY_JSON:{...} lines, which Company of Heroes 2
writes to warnings.log. This tool collects them and writes parity_probes.json
and parity_probes.md outside the repo. The game empties warnings.log at every
start, so run this before starting the game again.

A case that is missing, invalid or cut short is named as such. A value that was
not measured stays null and is never counted as zero. Usable repeats of the same
case are pooled over all runs in the log, so a rerun adds to the sample. Use
--run to look at one run alone.
"""

import argparse
import json
import os
import re
import statistics
import sys
import tempfile
from datetime import datetime
from pathlib import Path

# Keep the import below from leaving a cache folder next to the scripts.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from parse_warnings_log import candidate_logs, parse_payload  # noqa: E402

PREFIX = "POZ2_PARITY_JSON:"
DONE = "POZ2_PARITY_DONE"
LINE_SCHEMA = "poz2.parity-probe.v1"
SCHEMA = "poz2.parity-report.v1"
PROBES = (
    "suppression",
    "point_blank",
    "target_priority",
    "capture",
    "bunker_upgrades",
    "barrage",
)
STATUSES = ("ok", "invalid", "timeout", "error", "skipped", "truncated", "missing")
SELF = Path(__file__).resolve()
REPO = SELF.parents[2]
MARKER_FILE = Path("tools/retail-runner") / SELF.name
VOLLEY_GAP_S = 0.4
SPLIT_HEAD = ("piece", "pieces")
# What a repeat that never got there means: the value is above the limit. The
# second entry has to be measured first, else the question did not come up.
LIMITED = {
    "to_suppressed_s": ("fire_limit_s", None),
    "to_pinned_s": ("fire_limit_s", None),
    "cease_to_unpinned_s": ("recovery_limit_s", "to_pinned_s"),
    "cease_to_normal_s": ("recovery_limit_s", "to_suppressed_s"),
}
# A garrison case and its open control may differ this much in distance.
SAME_DISTANCE_M = 1.0
NOT_METRICS = {
    "t", "rep", "attempt", "sample_interval_s", "piece", "pieces", "duration_s",
}


def default_out_dir():
    root = os.environ.get("POZ2_PARITY_DIR")
    if root:
        return Path(root).expanduser()
    return Path.home() / "data-home" / "ai-data" / "poz2-parity" / "retail-probes"


def is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def head_of_broken(text):
    """What a cut line still says about the case it belonged to."""
    head = {}
    for key in ("run", "probe", "case", "kind", "status"):
        match = re.search(r'"%s":"([^"]*)"' % key, text)
        if match:
            head[key] = match.group(1)
    for key in ("rep", "attempt"):
        match = re.search(r'"%s":(\d+)[,}]' % key, text)
        if match:
            head[key] = int(match.group(1))
    return head


def read_lines(text):
    records, broken, done, raw = [], [], set(), []
    for number, line in enumerate(text.splitlines(), start=1):
        if DONE in line:
            raw.append(line)
            match = re.search(DONE + r"\s+(\S+)", line)
            if match:
                done.add(match.group(1))
        start = line.find(PREFIX)
        if start < 0:
            continue
        raw.append(line)
        # Two records on one line happen when a line break is lost.
        for part in line[start + len(PREFIX):].split(PREFIX):
            value, error = parse_payload(part)
            if error is None and value.get("schema") == LINE_SCHEMA and value.get("run"):
                records.append(value)
            else:
                head = head_of_broken(part)
                head["line"] = number
                head["problem"] = error or "not a parity record"
                broken.append(head)
    return records, broken, done, raw


def join_pieces(records, broken):
    """Long records arrive as several lines with the same head."""
    whole, groups = [], {}
    for record in records:
        if not record.get("pieces"):
            whole.append(record)
            continue
        key = tuple(record.get(k) for k in ("run", "probe", "case", "kind", "rep", "attempt", "t"))
        if key not in groups:
            groups[key] = {}
            whole.append(key)
        groups[key][record.get("piece")] = record
    out = []
    for item in whole:
        if not isinstance(item, tuple):
            out.append(item)
            continue
        pieces = groups[item]
        first = next(iter(pieces.values()))
        wanted = first["pieces"]
        merged = {}
        for number in sorted(pieces, key=str):
            merged.update(pieces[number])
        for key in SPLIT_HEAD:
            merged.pop(key, None)
        if len(pieces) < wanted:
            merged["incomplete"] = "%d of %d lines" % (len(pieces), wanted)
            broken.append({
                "run": first.get("run"), "probe": first.get("probe"), "case": first.get("case"),
                "kind": first.get("kind"), "rep": first.get("rep"),
                "problem": "record incomplete, " + merged["incomplete"],
            })
        out.append(merged)
    return out


def join_series(records):
    found = {}
    for record in records:
        if record.get("kind") != "series":
            continue
        key = tuple(record.get(k) for k in ("run", "probe", "case", "rep", "attempt", "series"))
        entry = found.setdefault(key, {"columns": record.get("columns"), "parts": {}, "wanted": record.get("parts")})
        entry["parts"][record.get("part")] = record.get("rows") or []
    out = {}
    for key, entry in found.items():
        rows = []
        for number in sorted(entry["parts"], key=lambda n: n if is_number(n) else 0):
            rows.extend(entry["parts"][number])
        out[key] = {
            "columns": entry["columns"],
            "rows": rows,
            "complete": len(entry["parts"]) == entry["wanted"],
        }
    return out


def spread(values):
    """Median, range and count of the measured values. None when there are none."""
    numbers = [value for value in values if is_number(value)]
    if not numbers:
        return None
    return {
        "median": round(statistics.median(numbers), 4),
        "min": round(min(numbers), 4),
        "max": round(max(numbers), 4),
        "n": len(numbers),
    }


def ratio(a, b):
    if not is_number(a) or not is_number(b) or b == 0:
        return None
    return round(a / b, 4)


def middle(entry):
    return entry["median"] if entry else None


def metric(case, name):
    if not case:
        return None
    return case["summary"].get(name)


def volleys(rows):
    """Group damage ticks that follow each other closely into one volley."""
    out, last = [], None
    for row in rows:
        if len(row) < 2 or not is_number(row[0]) or not is_number(row[1]):
            continue
        if last is None or row[0] - last > VOLLEY_GAP_S:
            out.append(0)
        out[-1] += row[1]
        last = row[0]
    return out


def gaps(times):
    return [round(b - a, 4) for a, b in zip(times, times[1:])]


def add_series_facts(probe, rep, series):
    """Values the script leaves to the reader, taken from complete series only."""
    if probe == "point_blank":
        hits = series.get("hits")
        if hits and hits["complete"]:
            amounts = volleys(hits["rows"])
            rep["volleys_with_damage"] = len(amounts)
            rep["damage_per_volley"] = spread(amounts)
        elif not hits and rep.get("hit_ticks") == 0:
            rep["volleys_with_damage"] = 0
    if probe == "barrage":
        impacts = series.get("impacts")
        if impacts and impacts["complete"]:
            times = [row[1] for row in impacts["rows"] if len(row) > 1 and is_number(row[1])]
            rep["impact_times_s"] = times
            rep["impact_gaps_s"] = gaps(times)


def distances(rep):
    """Closest, mean and farthest pair over the start and the end of a repeat."""
    ends = [d for d in (rep.get("distance_start_m"), rep.get("distance_end_m")) if isinstance(d, dict)]
    for name, key, pick in (("distance_min_m", "min", min), ("distance_max_m", "max", max)):
        values = [d.get(key) for d in ends if is_number(d.get(key))]
        if values:
            rep[name] = pick(values)
    values = [d.get("mean") for d in ends if is_number(d.get("mean"))]
    if values:
        rep["distance_mean_m"] = round(statistics.mean(values), 4)


def build_case(name, reps, expected):
    out = {"expected_reps": expected, "reps": reps, "counts": {}, "summary": {}}
    for status in STATUSES:
        count = sum(1 for rep in reps if rep["status"] == status)
        if count:
            out["counts"][status] = count
    good = [rep for rep in reps if rep["status"] == "ok"]
    keys = {key for rep in good for key, value in rep.items() if is_number(value)} - NOT_METRICS
    keys |= {key for key in LIMITED if any(key in rep for rep in good)}
    for key in sorted(keys):
        values = [rep.get(key) for rep in good]
        entry = spread(values)
        limit_key, needs = LIMITED.get(key, (None, None))
        short = [
            rep for rep in good
            if limit_key and key in rep and rep[key] is None and (needs is None or is_number(rep.get(needs)))
        ]
        if entry is None and not short:
            continue
        if entry is None:
            entry = {"median": None, "min": None, "max": None, "n": 0}
        if short:
            limits = [rep[limit_key] for rep in short if is_number(rep.get(limit_key))]
            entry["not_reached"] = len(short)
            entry["limit_s"] = min(limits) if limits else None
        entry["not_measured"] = len(good) - entry["n"] - len(short)
        out["summary"][key] = entry
    return out


def compare_to_open(case, base, key):
    """A ratio of medians. Repeats that never got there make it a lower bound."""
    ours, theirs = metric(case, key), metric(base, key)
    value = ratio(middle(ours), middle(theirs))
    if value is None or theirs.get("not_reached"):
        return {key + "_ratio_to_open": None}
    if ours.get("not_reached"):
        return {key + "_ratio_to_open": None, key + "_ratio_to_open_at_least": value}
    return {key + "_ratio_to_open": value}


def saw_fire(case):
    """True, False or None for a one-weapon case, None when nothing is usable."""
    good = [rep for rep in (case or {}).get("reps", []) if rep["status"] == "ok"]
    if not good:
        return None
    return any(rep.get("damage_seen") or rep.get("attack_seen") for rep in good)


def fired_at_infantry(name, cases):
    """Silence alone proves little, so a "no" needs a second check that agrees."""
    seen = saw_fire(cases[name])
    if seen is None or seen:
        return "yes" if seen else None
    tank, _, weapon = name.partition(".only_")
    if weapon.startswith("coaxial"):
        # The coaxial gun may fall silent because its mount was switched off.
        plain = tank + ".only_coaxial"
        harmless = plain + "_main_gun_harmless"
        other = saw_fire(cases.get(harmless if name == plain else plain))
        if other:
            return "not in this setup, but yes in the other coaxial case"
        # Only the case with the main gun on can say no.
        return "no" if saw_fire(cases.get(harmless)) is False and other is False else "inconclusive"
    silent = sum(1 for rep in cases[name]["reps"] if rep["status"] == "ok")
    return "no" if silent >= 2 else "inconclusive, seen silent once"


def derive(probe, cases):
    out = {}
    if probe == "suppression":
        for name, case in cases.items():
            gun, _, cover = name.rpartition(".")
            if cover == "open" or not gun:
                continue
            base = cases.get(gun + ".open")
            out[name] = {}
            for key in ("to_suppressed_s", "to_pinned_s"):
                out[name].update(compare_to_open(case, base, key))
    elif probe == "point_blank":
        for name, case in cases.items():
            cover, _, distance = name.partition(".")
            if cover in ("open", "garrison_control") or not distance:
                continue
            # A house puts its men at another distance than the open case.
            control = ("garrison_control." if cover == "garrison" else "open.") + distance
            base = cases.get(control)
            value = ratio(middle(metric(case, "damage_per_s")), middle(metric(base, "damage_per_s")))
            if cover == "garrison":
                ours, theirs = (middle(metric(c, "distance_mean_m")) for c in (case, base))
                if ours is None or theirs is None or abs(ours - theirs) > SAME_DISTANCE_M:
                    value = None
            out[name] = {"damage_ratio_to_open": value, "compared_with": control if base else None}
    elif probe == "target_priority":
        for name, case in cases.items():
            good = [rep for rep in case["reps"] if rep["status"] == "ok"]
            if ".only_" in name:
                out[name] = {"fired_at_infantry": fired_at_infantry(name, cases)}
                continue
            sources = sorted({str(rep.get("target_source")) for rep in good})
            if ".control." in name:
                out[name] = {"engaged_alone": bool(good) if case["reps"] else None, "source": sources}
                continue
            out[name] = {
                outcome: sum(1 for rep in good if rep.get("outcome") == outcome)
                for outcome in ("held", "split", "switched")
            }
            out[name].update({"usable": len(good), "source": sources})
    elif probe == "capture":
        base = cases.get("standard")
        for name, case in cases.items():
            out[name] = {
                "revert_ratio": ratio(
                    middle(metric(case, "revert_rate_per_s")), middle(metric(base, "revert_rate_per_s"))
                ),
                "capture_ratio": ratio(
                    middle(metric(case, "capture_rate_per_s")), middle(metric(base, "capture_rate_per_s"))
                ),
            }
    elif probe == "bunker_upgrades":
        for name, case in cases.items():
            for rep in case["reps"]:
                if rep["status"] == "ok":
                    out[name] = {
                        key: rep.get(key)
                        for key in (
                            "first", "second", "second_accepted", "has_first_at_end",
                            "has_second_at_end", "path_respects_requirements", "order_path",
                        )
                    }
    elif probe == "barrage":
        for name, case in cases.items():
            good = [rep for rep in case["reps"] if rep["status"] == "ok"]
            out[name] = {
                "launch_gap_s": spread([g for rep in good for g in rep.get("launch_gaps_s") or []]),
                "impact_gap_s": spread([g for rep in good for g in rep.get("impact_gaps_s") or []]),
            }
            for key, field in (
                ("launch_methods", "launch_method"), ("impact_methods", "impact_method"),
                ("orders", "worked_order"), ("directions", "direction_given"),
            ):
                out[name][key] = sorted({str(rep[field]) for rep in good if rep.get(field)})
    return out


def expected_cases(records, run, probe):
    out = []
    for record in records:
        if record.get("kind") == "plan" and record["run"] == run and record.get("probe") == probe:
            for item in record.get("expected") or []:
                name, _, rep = str(item).rpartition("#")
                if name and rep.isdigit():
                    out.append((name, int(rep)))
    return out


def read_run(probe, run, records, series, broken, finished):
    """All repeats of one run, by case name and repeat number."""
    found = {}
    for record in records:
        if record.get("kind") != "case" or record["run"] != run or record.get("probe") != probe:
            continue
        rep = {k: v for k, v in record.items() if k not in ("schema", "probe", "case", "kind")}
        rep["status"] = str(rep.get("status") or "truncated")
        if rep.get("incomplete"):
            rep["status_logged"] = rep["status"]
            rep["status"] = "truncated"
            rep["reason"] = "record incomplete in the log, " + rep["incomplete"]
        parts = {
            key[5]: value for key, value in series.items()
            if key[:5] == (run, probe, record.get("case"), record.get("rep"), record.get("attempt"))
        }
        cut = sorted(name for name, value in parts.items() if not value["complete"])
        if cut:
            rep["cut_series"] = cut
        add_series_facts(probe, rep, parts)
        if probe == "point_blank":
            distances(rep)
        found[(str(record.get("case")), record.get("rep"))] = rep
    for item in broken:
        if item.get("run") == run and item.get("probe") == probe and item.get("kind") == "case":
            key = (item.get("case"), item.get("rep"))
            if key[0] and key not in found:
                found[key] = {"run": run, "rep": key[1], "status": "truncated", "reason": "line cut short in the log"}
    for key in expected_cases(records, run, probe):
        if key not in found:
            why = "the run ended without it" if finished else "the run did not finish"
            found[key] = {"run": run, "rep": key[1], "status": "missing", "reason": why}
    return found


def build_probe(probe, runs, records, series, broken, done):
    """Pools the runs. A repeat that one run lacks and another has is not missing."""
    by_run = {run: read_run(probe, run, records, series, broken, run in done) for run in runs}
    measured = {key for found in by_run.values() for key, rep in found.items() if rep["status"] == "ok"}
    names, wanted, pooled = [], {}, {}
    for run in runs:
        expected = expected_cases(records, run, probe)
        for name, _ in expected + list(by_run[run]):
            if name not in names:
                names.append(name)
        for name in {name for name, _ in expected}:
            count = sum(1 for item in expected if item[0] == name)
            wanted[name] = max(wanted.get(name, 0), count)
        for key, rep in by_run[run].items():
            if rep["status"] == "missing" and key in measured:
                continue
            pooled.setdefault(key[0], []).append(rep)
    cases = {}
    for name in names:
        reps = sorted(
            pooled.get(name, []),
            key=lambda rep: (runs.index(rep["run"]), rep.get("rep") if is_number(rep.get("rep")) else 0),
        )
        cases[name] = build_case(name, reps, wanted.get(name))
    counts = {}
    for case in cases.values():
        for status, count in case["counts"].items():
            counts[status] = counts.get(status, 0) + count
    return {
        "runs": [
            {
                "run": run,
                "finished": run in done,
                "ok": sum(1 for rep in by_run[run].values() if rep["status"] == "ok"),
            }
            for run in runs
        ],
        "plan_known": all(expected_cases(records, run, probe) for run in runs),
        "counts": counts,
        "cases": cases,
        "derived": derive(probe, cases),
    }


def run_order(records):
    order = []
    for record in records:
        if record["run"] not in order:
            order.append(record["run"])
    return order


def has_run(records, run, probe):
    return any(
        r["run"] == run and r.get("probe") == probe and r.get("kind") in ("plan", "case") for r in records
    )


def build_report(text, source, wanted_run=None):
    records, broken, done, raw = read_lines(text)
    records = join_pieces(records, broken)
    order = run_order(records)
    if wanted_run is not None:
        if wanted_run not in order:
            raise SystemExit("run %s is not in this log. Runs: %s" % (wanted_run, ", ".join(order) or "none"))
        used = [wanted_run]
    else:
        used = order
    series = join_series(records)
    probes = {}
    for probe in PROBES:
        runs = [run for run in used if has_run(records, run, probe)]
        probes[probe] = build_probe(probe, runs, records, series, broken, done) if runs else None
    session = [
        {k: v for k, v in r.items() if k != "schema"}
        for r in records
        if r.get("probe") == "session" and r["run"] in used and r.get("kind") in ("case", "done", "run_start")
    ]
    api = [
        {k: r.get(k) for k in ("run", "probe", "case", "api", "problem", "detail")}
        for r in records if r.get("kind") == "api" and r["run"] in used
    ]
    report = {
        "schema": SCHEMA,
        "written": datetime.now().astimezone().isoformat(timespec="seconds"),
        "source_log": str(source),
        "runs": [{"run": run, "finished": run in done} for run in order],
        "probes": probes,
        "session": session,
        "api_problems": api,
        "broken_lines": broken,
    }
    return report, raw


# ---------------------------------------------------------------------------
# The readable report
# ---------------------------------------------------------------------------


def show(value):
    if value is None:
        return "not measured"
    if isinstance(value, bool):
        return "yes" if value else "no"
    if isinstance(value, float):
        return ("%.3f" % value).rstrip("0").rstrip(".") or "0"
    if isinstance(value, (list, tuple)):
        return ", ".join(show(item) for item in value) or "none"
    return str(value).replace("|", "/")


def show_spread(entry):
    if not entry:
        return "not measured"
    late = entry.get("not_reached")
    within = "within the limit of %s s" % show(entry["limit_s"]) if is_number(entry.get("limit_s")) else "in time"
    if not entry["n"]:
        return "not reached %s, %d of %d" % (within, late, late)
    text = "%s (%s to %s, n=%d)" % (show(entry["median"]), show(entry["min"]), show(entry["max"]), entry["n"])
    if late:
        text = "over %s, %d of %d not reached %s" % (text, late, entry["n"] + late, within)
    if entry.get("not_measured"):
        text += ", %d not measured" % entry["not_measured"]
    return text


def show_derived(derived, key):
    if derived.get(key + "_at_least") is not None:
        return "at least " + show(derived[key + "_at_least"])
    if key not in derived:
        return ""
    value = derived[key]
    return show_spread(value) if isinstance(value, dict) else show(value)


def show_counts(case):
    return ", ".join("%d %s" % (count, status) for status, count in case["counts"].items()) or "none"


COLUMNS = {
    "suppression": (
        ("To suppressed, s", "to_suppressed_s"),
        ("To pinned, s", "to_pinned_s"),
        ("Cease-fire to unpinned, s", "cease_to_unpinned_s"),
        ("Unpinned to normal, s", "unpinned_to_normal_s"),
        ("Cease-fire to normal, s", "cease_to_normal_s"),
    ),
    "point_blank": (
        ("Damage in the window", "damage"),
        ("Damage per s", "damage_per_s"),
        ("Share of squad health", "damage_share"),
        ("Volleys with damage", "volleys_with_damage"),
        ("Closest pair, m", "distance_min_m"),
        ("Mean distance, m", "distance_mean_m"),
        ("Farthest pair, m", "distance_max_m"),
    ),
    "target_priority": (
        ("Engaged alone after, s", "engaged_after_s"),
        ("First on both after, s", "split_after_s"),
        ("On the tank alone after, s", "switch_after_s"),
        ("First damage on tank, s", "first_damage_on_tank_after_s"),
        ("Last damage on infantry, s", "last_damage_on_infantry_after_s"),
        ("Damage", "damage"),
    ),
    "capture": (
        ("Revert, s", "revert_s"),
        ("Capture, s", "capture_s"),
        ("Whole, s", "full_s"),
    ),
    "bunker_upgrades": (
        ("First done, s", "first_completed_s"),
        ("Second done, s", "second_completed_s"),
    ),
    "barrage": (
        ("Launches", "launches"),
        ("Impacts", "impacts"),
    ),
}

DERIVED = {
    "suppression": (("Pinned, ratio to open", "to_pinned_s_ratio_to_open"),
                    ("Suppressed, ratio to open", "to_suppressed_s_ratio_to_open")),
    "point_blank": (("Damage, ratio to open", "damage_ratio_to_open"), ("Compared with", "compared_with")),
    "target_priority": (("Held infantry", "held"), ("Split", "split"), ("Switched", "switched"),
                        ("Enemy tank engaged when alone", "engaged_alone"),
                        ("Fired at infantry", "fired_at_infantry"), ("Source", "source")),
    "capture": (("Revert ratio", "revert_ratio"), ("Capture ratio", "capture_ratio")),
    "bunker_upgrades": (("Second accepted", "second_accepted"), ("Has first", "has_first_at_end"),
                        ("Has second", "has_second_at_end"),
                        ("Order path keeps requirements", "path_respects_requirements")),
    "barrage": (("Gap between launches, s", "launch_gap_s"), ("Gap between impacts, s", "impact_gap_s"),
                ("Launch method", "launch_methods"), ("Impact method", "impact_methods"),
                ("Order that worked", "orders"), ("Direction given", "directions")),
}


def table(lines, head, rows):
    lines.append("| " + " | ".join(head) + " |")
    lines.append("|" + " --- |" * len(head))
    for row in rows:
        lines.append("| " + " | ".join(row) + " |")
    lines.append("")


def ground_lines(report):
    """The test ground of each run, since a small one weakens some answers."""
    out = []
    for record in report["session"]:
        if record.get("case") != "test_ground" or record.get("kind") != "case":
            continue
        if record.get("status") != "ok":
            out.append("- Run %s: none, %s" % (record["run"], show(record.get("reason"))))
            continue
        text = "- Run %s: %s, clear radius %s m, height range %s m" % (
            record["run"], show(record.get("quality")), show(record.get("clearance_m")), show(record.get("height_range_m")))
        if record.get("how"):
            text += ", " + str(record["how"]).replace("_", " ")
        if record.get("quality") != "good":
            text += ". **Too small for a fair target_priority result**"
        out.append(text)
    return out


def markdown(report):
    lines = [
        "# Retail parity probes",
        "",
        "Written %s." % report["written"],
        "",
        "Values are the median, then the range and the number of usable repeats.",
        "Only cases with status ok count, from all runs in the log. \"Not measured\" is not a zero.",
        "\"Over\" and \"at least\" mean that some repeats never got there in time.",
        "",
        "## Test ground",
        "",
    ]
    lines += ground_lines(report) or ["Not in the log."]
    lines.append("")
    for probe in PROBES:
        data = report["probes"][probe]
        lines += ["## " + probe.replace("_", " ").capitalize(), ""]
        if data is None:
            lines += ["Missing: no run in this log has this probe.", ""]
            continue
        lines.append("Runs used: %s." % ", ".join(
            "%s (%d ok%s)" % (run["run"], run["ok"], "" if run["finished"] else ", did not finish")
            for run in data["runs"]))
        if not data["plan_known"]:
            lines.append("The list of expected cases is not in the log, so missing cases cannot be named.")
        lines.append("")
        head = ["Case", "Repeats"] + [c[0] for c in COLUMNS[probe]] + [c[0] for c in DERIVED[probe]]
        rows = []
        for name, case in data["cases"].items():
            row = [name, show_counts(case)]
            row += [show_spread(metric(case, key)) for _, key in COLUMNS[probe]]
            derived = data["derived"].get(name) or {}
            row += [show_derived(derived, key) for _, key in DERIVED[probe]]
            rows.append(row)
        table(lines, head, rows)
        bad = [
            (name, rep) for name, case in data["cases"].items()
            for rep in case["reps"] if rep["status"] != "ok"
        ]
        if bad:
            lines += ["Not usable:", ""]
            for name, rep in bad:
                lines.append("- %s #%s in run %s: %s, %s" % (
                    name, show(rep.get("rep")), rep["run"], rep["status"], show(rep.get("reason"))))
            lines.append("")
    if report["api_problems"]:
        lines += ["## Calls the game did not accept", ""]
        for item in report["api_problems"]:
            lines.append("- %s: %s, first in %s %s. %s" % (
                item["api"], item["problem"], item["probe"], item["case"], show(item["detail"] or "")))
        lines.append("")
    if report["broken_lines"]:
        lines += ["## Broken lines", "", "%d lines in the log were cut or not readable." % len(report["broken_lines"]), ""]
    return "\n".join(lines).rstrip() + "\n"


# ---------------------------------------------------------------------------
# Files and commands
# ---------------------------------------------------------------------------


def check_outside_repo(folder):
    folder = folder.expanduser().resolve()
    for place in (folder, *folder.parents):
        if place == REPO or (place / MARKER_FILE).exists():
            raise SystemExit(
                "Refusing to write retail measurements inside the repo (%s). Set POZ2_PARITY_DIR to a private folder." % folder
            )
    return folder


def write_text(path, text):
    handle, name = tempfile.mkstemp(prefix=path.name + ".", dir=str(path.parent))
    with os.fdopen(handle, "w", encoding="utf-8") as stream:
        stream.write(text)
    os.replace(name, path)


def find_log(given):
    if given:
        path = Path(given).expanduser()
        if not path.is_file():
            raise SystemExit("No log at %s" % path)
        return path
    logs = candidate_logs()
    if not logs:
        raise SystemExit("No warnings.log found. Pass it with --log PATH.")
    return logs[0]


def list_runs(text):
    records, broken, done, _ = read_lines(text)
    order = run_order(records)
    if not order:
        print("No parity runs in this log.")
        return 1
    for run in order:
        cases = [r for r in records if r["run"] == run and r.get("kind") == "case" and r.get("probe") != "session"]
        seen = {(r.get("case"), r.get("rep"), r.get("probe")): r.get("status") for r in cases}
        probes = [p for p in PROBES if has_run(records, run, p)]
        good = sum(1 for status in seen.values() if status == "ok")
        print("%s  %s  %d cases, %d ok  %s" % (
            run, "finished" if run in done else "not finished", len(seen), good, ", ".join(probes)))
    if broken:
        print("%d broken lines" % len(broken))
    return 0


def console_line():
    script = SELF.with_name("scar_parity_probes.scar")
    return 'dofile("Z:%s")' % script.as_posix()


def run_parse(log_path, wanted_run):
    folder = check_outside_repo(default_out_dir())
    text = log_path.read_text(encoding="utf-8", errors="replace")
    report, raw = build_report(text, log_path, wanted_run)
    if not report["runs"]:
        print("No parity lines in %s. Nothing written." % log_path, file=sys.stderr)
        return 2
    folder.mkdir(parents=True, exist_ok=True, mode=0o700)
    # The game empties its log at the next start, so keep the lines themselves.
    raw_dir = folder / "raw"
    raw_dir.mkdir(exist_ok=True, mode=0o700)
    stamp = datetime.fromtimestamp(log_path.stat().st_mtime).strftime("%Y%m%d-%H%M%S")
    write_text(raw_dir / ("parity-lines-%s.log" % stamp), "\n".join(raw) + "\n")
    write_text(folder / "parity_probes.json", json.dumps(report, indent=2, sort_keys=True) + "\n")
    write_text(folder / "parity_probes.md", markdown(report))
    for probe in PROBES:
        data = report["probes"][probe]
        if data is None:
            print("%-16s missing" % probe)
            continue
        counts = ", ".join("%d %s" % (data["counts"][s], s) for s in STATUSES if s in data["counts"])
        cut = [run["run"] for run in data["runs"] if not run["finished"]]
        print("%-16s %s%s" % (probe, counts or "no cases", " (not finished: %s)" % ", ".join(cut) if cut else ""))
    if report["broken_lines"]:
        print("%d broken lines" % len(report["broken_lines"]))
    print("Wrote %s and parity_probes.json" % (folder / "parity_probes.md"))
    return 0


# ---------------------------------------------------------------------------
# Self-test on made-up lines
# ---------------------------------------------------------------------------


def fake(run, probe, case, kind, **fields):
    record = {"schema": LINE_SCHEMA, "run": run, "probe": probe, "case": case, "kind": kind,
              "t": fields.pop("t", 1), "sample_interval_s": 0.125}
    record.update(fields)
    return "12:00:01.50   " + PREFIX + json.dumps(record, separators=(",", ":"))


def fake_report(*lines):
    report, _ = build_report("\n".join(lines), "made up")
    return report, markdown(report)


def self_test_rules(check):
    """The rules that keep a weak measurement from reading as a strong one."""
    a, b = "r1-8-1111", "r2-9-2222"

    def case(run, probe, name, rep, **fields):
        return fake(run, probe, name, "case", rep=rep, attempt=1, status=fields.pop("status", "ok"), **fields)

    # Some repeats never got there: a lower bound, never a plain median.
    report, text = fake_report(
        case(a, "suppression", "gun.open", 1, to_suppressed_s=2, to_pinned_s=4, cease_to_unpinned_s=3,
             fire_limit_s=25, recovery_limit_s=40),
        case(a, "suppression", "gun.open", 2, to_suppressed_s=2, to_pinned_s=None, cease_to_unpinned_s=None,
             fire_limit_s=25, recovery_limit_s=40),
        case(a, "suppression", "gun.heavy", 1, to_suppressed_s=20, to_pinned_s=22, fire_limit_s=25),
        case(a, "suppression", "gun.heavy", 2, to_suppressed_s=None, to_pinned_s=None, fire_limit_s=25),
    )
    sup = report["probes"]["suppression"]
    entry = sup["cases"]["gun.heavy"]["summary"]["to_suppressed_s"]
    check(entry["n"] == 1 and entry["not_reached"] == 1 and entry["limit_s"] == 25, "not reached is counted")
    check(sup["derived"]["gun.heavy"]["to_suppressed_s_ratio_to_open"] is None, "no plain ratio from a lower bound")
    check(sup["derived"]["gun.heavy"]["to_suppressed_s_ratio_to_open_at_least"] == 10, "ratio at least")
    check(sup["derived"]["gun.heavy"].get("to_pinned_s_ratio_to_open_at_least") is None, "no bound over a bound")
    check("over 20 (20 to 20, n=1), 1 of 2 not reached within the limit of 25 s" in text, "lower bound is said")
    check("at least 10" in text, "ratio bound is said")
    entry = sup["cases"]["gun.open"]["summary"]["cease_to_unpinned_s"]
    check(entry["not_measured"] == 1 and "not_reached" not in entry, "never pinned is no slow recovery")

    # A short rerun adds to the first run and takes nothing away.
    plan = ["open.9m#1", "open.9m#2", "heavy.9m#1", "heavy.9m#2"]
    spot = {"min": 8.9, "mean": 9.2, "max": 9.6}
    lines = [fake(a, "point_blank", "plan", "plan", expected=plan)]
    lines += [case(a, "point_blank", "open.9m", n, damage_per_s=8, distance_start_m=spot,
                   distance_end_m={"min": 8.8, "mean": 9.4, "max": 9.7}) for n in (1, 2)]
    lines += [case(a, "point_blank", "heavy.9m", 1, damage_per_s=4),
              case(a, "point_blank", "heavy.9m", 2, status="invalid", reason="wrong_distance", damage_per_s=99),
              "x " + DONE + " " + a,
              fake(a, "session", "test_ground", "case", status="ok", quality="poor", clearance_m=15),
              fake(b, "point_blank", "plan", "plan", expected=plan),
              case(b, "point_blank", "open.9m", 1, damage_per_s=11)]
    report, text = fake_report(*lines)
    blank = report["probes"]["point_blank"]
    check([run["ok"] for run in blank["runs"]] == [3, 1], "ok cases of each run")
    check(blank["cases"]["open.9m"]["counts"] == {"ok": 3}, "repeats are pooled, not missing")
    check(blank["cases"]["heavy.9m"]["counts"] == {"ok": 1, "invalid": 1, "missing": 1}, "still missing in both")
    check(blank["derived"]["heavy.9m"]["damage_ratio_to_open"] == 0.5, "the first run still gives its ratio")
    entry = blank["cases"]["open.9m"]["summary"]
    check(entry["distance_min_m"]["min"] == 8.8 and entry["distance_max_m"]["max"] == 9.7, "distance of both ends")
    check("Farthest pair, m" in text and "9.7" in text, "distances are shown")
    check("poor, clear radius 15 m" in text and "Too small" in text, "poor ground is shown")

    # A house is compared with open ground at its own distance only.
    def garrison(control):
        report, _ = fake_report(
            case(a, "point_blank", "open.5m", 1, damage_per_s=20, distance_start_m={"min": 5, "mean": 5, "max": 5}),
            case(a, "point_blank", "garrison.5m", 1, damage_per_s=3, distance_start_m={"min": 7, "mean": 8, "max": 9}),
            case(a, "point_blank", "garrison_control.5m", 1, damage_per_s=6,
                 distance_start_m={"min": 7, "mean": control, "max": 9}))
        return report["probes"]["point_blank"]["derived"]["garrison.5m"]["damage_ratio_to_open"]

    check(garrison(8.2) == 0.5, "house against its control")
    check(garrison(10) is None, "no ratio for another distance")

    # Held, split and switched are three answers. Silence needs a second check.
    def tank(*cases):
        report, _ = fake_report(*[case(a, "target_priority", name, rep, **fields) for name, rep, fields in cases])
        return report["probes"]["target_priority"]["derived"]

    fire, silent = {"damage_seen": True}, {"damage_seen": False, "attack_seen": False}
    got = tank(("t.auto.front", 1, {"outcome": "split"}), ("t.auto.front", 2, {"outcome": "held"}),
               ("t.control.front", 1, {}), ("t.control.flank", 1, {"status": "invalid"}),
               ("t.only_hull_mg", 1, silent), ("t.only_main_gun", 1, fire), ("t.only_coaxial", 1, silent))
    front = got["t.auto.front"]
    check((front["held"], front["split"], front["switched"]) == (1, 1, 0), "a split is no switch")
    check(got["t.control.front"]["engaged_alone"] and not got["t.control.flank"]["engaged_alone"], "controls")
    check(got["t.only_main_gun"]["fired_at_infantry"] == "yes", "fire seen")
    check(got["t.only_hull_mg"]["fired_at_infantry"].startswith("inconclusive"), "silent once")
    check(got["t.only_coaxial"]["fired_at_infantry"] == "inconclusive", "coaxial without its mount")
    harmless = "t.only_coaxial_main_gun_harmless"
    got = tank(("t.only_coaxial", 1, silent), (harmless, 1, silent))
    check(got["t.only_coaxial"]["fired_at_infantry"] == "no" and got[harmless]["fired_at_infantry"] == "no", "both silent")
    got = tank(("t.only_coaxial", 1, silent), (harmless, 1, fire))
    check(got[harmless]["fired_at_infantry"] == "yes" and "yes" in got["t.only_coaxial"]["fired_at_infantry"], "mount matters")


def self_test():
    checks = 0

    def check(condition, message):
        nonlocal checks
        checks += 1
        if not condition:
            raise AssertionError(message)

    a, b = "r1-8-1111", "r2-9-2222"
    lines = [
        "RELICCOH2 started at 2000-01-01",
        fake(a, "suppression", "plan", "plan", expected=["gun.open#1", "gun.open#2", "gun.light#1", "gun.heavy#1", "gun.heavy#2"]),
        fake(a, "suppression", "gun.open", "case", rep=1, status="ok", to_pinned_s=4, to_suppressed_s=2, fire_limit_s=25),
        fake(b, "capture", "plan", "plan", expected=["standard#1", "slow#1", "gone#1"]),
        fake(a, "suppression", "gun.open", "case", rep=2, status="ok", to_pinned_s=6, to_suppressed_s=2, fire_limit_s=25),
        fake(a, "suppression", "gun.light", "case", rep=1, status="invalid", reason="cover_not_taken", to_pinned_s=99),
        # One record in two pieces, with another run in between.
        fake(a, "suppression", "gun.heavy", "case", rep=1, attempt=1, status="ok", piece=1, pieces=2, to_pinned_s=None),
        fake(b, "capture", "standard", "case", rep=1, status="ok", capture_rate_per_s=0.5, revert_rate_per_s=0.25),
        fake(a, "suppression", "gun.heavy", "case", rep=1, attempt=1, status="ok", piece=2, pieces=2, to_suppressed_s=8),
        fake(a, "suppression", "gun.heavy", "case", rep=2, status="ok", to_suppressed_s=8)[:-30],
        fake(b, "capture", "slow", "case", rep=1, status="ok", capture_rate_per_s=0.4, revert_rate_per_s=None),
        fake(b, "point_blank", "open.5m", "case", rep=1, attempt=1, status="ok", damage=30, damage_per_s=3, hit_ticks=3),
        fake(b, "point_blank", "open.5m", "series", rep=1, attempt=1, series="hits", part=2, parts=2,
             columns=["t", "damage"], rows=[[2, 10]]),
        fake(b, "point_blank", "open.5m", "series", rep=1, attempt=1, series="hits", part=1, parts=2,
             columns=["t", "damage"], rows=[[0, 10], [0.125, 10]]),
        fake(b, "point_blank", "heavy.5m", "case", rep=1, attempt=1, status="ok", damage=0, damage_per_s=0, hit_ticks=0),
        fake(b, "point_blank", "heavy.9m", "case", rep=1, attempt=1, status="ok", damage=5, damage_per_s=0.5, hit_ticks=1),
        fake(b, "barrage", "tube", "case", rep=1, attempt=1, status="ok", launches=3, launch_gaps_s=[1, 1.5],
             launch_method="GE_ProjectileFired", impact_method=None, impacts=None),
        fake(b, "session", "api", "api", api="Thing_Do", problem="missing", detail=""),
        "12:00:09.00   " + DONE + " " + b,
        "noise " + PREFIX + "{broken",
    ]
    report, raw = build_report("\n".join(lines), "made up")
    sup = report["probes"]["suppression"]
    check(sup["runs"] == [{"run": a, "finished": False, "ok": 3}], "unfinished run is named")
    check(sup["cases"]["gun.open"]["summary"]["to_pinned_s"] == {
        "median": 5, "min": 4, "max": 6, "n": 2, "not_measured": 0}, "median and range")
    check(sup["cases"]["gun.light"]["summary"] == {}, "invalid case gives no value")
    check(sup["cases"]["gun.light"]["counts"] == {"invalid": 1}, "invalid case is counted")
    heavy = sup["cases"]["gun.heavy"]
    check(heavy["counts"] == {"ok": 1, "truncated": 1}, "pieces joined, cut line named: %s" % heavy["counts"])
    pinned = heavy["summary"]["to_pinned_s"]
    check(pinned["n"] == 0 and pinned["median"] is None and pinned["not_reached"] == 1, "never pinned has no time")
    check(show_spread(pinned).startswith("not reached"), "never pinned is said")
    check(sup["derived"]["gun.heavy"]["to_suppressed_s_ratio_to_open"] == 4, "ratio to open")
    check(sup["derived"]["gun.heavy"]["to_pinned_s_ratio_to_open"] is None, "no ratio without a value")
    cap = report["probes"]["capture"]
    check(cap["runs"] == [{"run": b, "finished": True, "ok": 2}], "interleaved runs are told apart")
    check(cap["derived"]["slow"] == {"revert_ratio": None, "capture_ratio": 0.8}, "capture ratio")
    check(cap["cases"]["gone"]["counts"] == {"missing": 1}, "missing case is named")
    blank = report["probes"]["point_blank"]
    first = blank["cases"]["open.5m"]["reps"][0]
    check(first["volleys_with_damage"] == 2 and first["damage_per_volley"]["max"] == 20, "volleys")
    check(blank["derived"]["heavy.5m"]["damage_ratio_to_open"] == 0, "a measured zero is kept")
    check(blank["derived"]["heavy.9m"]["damage_ratio_to_open"] is None, "no control, no ratio")
    bar = report["probes"]["barrage"]
    check(bar["derived"]["tube"]["launch_gap_s"]["median"] == 1.25, "launch gaps")
    check(bar["derived"]["tube"]["impact_gap_s"] is None, "impacts not seen stay unmeasured")
    check(report["probes"]["bunker_upgrades"] is None, "absent probe")
    check(len(report["broken_lines"]) == 2, "broken lines counted: %d" % len(report["broken_lines"]))
    check(len(report["api_problems"]) == 1, "api problem kept")
    check(len(raw) == 19, "raw lines kept: %d" % len(raw))
    text = markdown(report)
    check("Missing: no run in this log has this probe." in text, "report names the absent probe")
    check("not measured" in text and "cover_not_taken" in text, "report names unusable cases")
    only, _ = build_report("\n".join(lines), "made up", a)
    check(only["probes"]["capture"] is None, "--run keeps to one run")
    empty, _ = build_report("nothing here\n", "made up")
    check(empty["runs"] == [], "empty log")
    check(json.loads(json.dumps(report)) == report, "plain JSON")
    self_test_rules(check)
    for place in (REPO, REPO / "tools", REPO / "new" / "deep"):
        try:
            check_outside_repo(place)
        except SystemExit:
            check(True, "")
        else:
            raise AssertionError("wrote inside the repo: %s" % place)
    print("self-test passed, %d checks" % checks)
    return 0


def parse_args(argv):
    parser = argparse.ArgumentParser(description="Report on the retail parity probes.")
    parser.add_argument("--log", help="path of warnings.log (found by itself if left out)")
    parser.add_argument("--run", help="use only this run id")
    parser.add_argument("--list", action="store_true", help="list the runs in the log and stop")
    parser.add_argument("--console-line", action="store_true", help="print the line to paste into the game console")
    parser.add_argument("--self-test", action="store_true", help="check the parser on made-up lines")
    return parser.parse_args(argv)


def main(argv):
    args = parse_args(argv)
    if args.self_test:
        return self_test()
    if args.console_line:
        print(console_line())
        return 0
    path = find_log(args.log)
    if args.list:
        return list_runs(path.read_text(encoding="utf-8", errors="replace"))
    return run_parse(path, args.run)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
