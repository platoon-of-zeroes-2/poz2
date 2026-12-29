"""Ranks findings and writes the three reports, always outside the repository."""

import json
import math
import subprocess
from collections import Counter, defaultdict
from datetime import datetime, timezone
from pathlib import Path

from poz2_source import REPO
from retail_model import output_dir

FIX = {
    "S": "safe to fix unattended",
    "M": "fix and flag for review",
    "H": "report only, a person decides",
}
TOP = 30
TEMPLATE = Path(__file__).with_name("dashboard.html")


def _git(*args):
    """Read-only git, without taking the index lock another session may need."""
    done = subprocess.run(["git", "--no-optional-locks", "-C", str(REPO), *args], capture_output=True, text=True)
    return done.stdout.strip() if done.returncode == 0 else ""


def clusters(ctx):
    """One entry per root cause, most important first."""
    groups = defaultdict(list)
    for finding in ctx.findings:
        groups[finding["cluster"]].append(finding)
    out = []
    for name, members in groups.items():
        members.sort(key=_order)
        spec = ctx.clusters[name]
        top = members[0]
        reach = max(finding["reach"] for finding in members)
        out.append({
            "id": name, "title": spec["title"], "fix_class": spec["fix_class"], "severity": spec["severity"],
            "note": spec.get("note", ""), "exposure": top["exposure"], "findings": len(members),
            "affected": max(finding["affected_count"] for finding in members),
            "score": top["score"], "priority": round(top["score"] * (1 + math.log10(1 + reach)), 3),
            "leads": [{"id": f["id"], "statement": f["statement"]}
                      for f in ([f for f in members if f["class"] in ("structure", "table")] or members[:1])[:4]],
        })
    out.sort(key=lambda c: (-c["priority"], c["id"]))
    for rank, cluster in enumerate(out, 1):
        cluster["rank"] = rank
    return out


def _order(finding):
    return (-finding["score"], -finding["reach"], finding["id"])


def build(ctx, ledger_notes):
    ranked = clusters(ctx)
    place = {cluster["id"]: cluster["rank"] for cluster in ranked}
    ctx.findings.sort(key=lambda f: (_order(f)[0], place[f["cluster"]], -f["reach"], f["id"]))
    target = output_dir() / "drift-report.json"
    before = set()
    if target.is_file():
        try:
            before = {finding["id"] for finding in json.loads(target.read_text(encoding="utf-8"))["findings"]}
        except (ValueError, KeyError, TypeError):
            ctx.notes.append("the previous report could not be read, so new and gone findings are not listed")
    now = {finding["id"] for finding in ctx.findings}
    return {
        "meta": {
            "generated": datetime.now(timezone.utc).isoformat(timespec="seconds"),
            "game_build": ctx.retail.build_id,
            "poz2_commit": _git("rev-parse", "--short", "HEAD"),
            "poz2_uncommitted_files": len(_git("status", "--porcelain", "--", "crates").splitlines()),
            "reachable_blueprints": len(ctx.graph.reachable()),
            "fields": len(ctx.entries),
            "dispositions": dict(Counter(entry["disposition"] for entry in ctx.entries.values()).most_common()),
            "findings": len(ctx.findings),
            "findings_by_fix_class": _count(ctx.findings),
            "clusters_by_fix_class": _count(ranked),
            "new_since_last_run": sorted(now - before) if before else [],
            "gone_since_last_run": sorted(before - now),
            "ledger": {key: len(value) for key, value in ledger_notes.items()},
            "notes": ctx.notes,
        },
        "clusters": ranked,
        "tables": ctx.tables,
        "interpreters": ctx.census,
        "findings": ctx.findings,
    }


def _count(items):
    counts = Counter(item["fix_class"] for item in items)
    return {key: counts.get(key, 0) for key in FIX}


def _cell(text):
    return str(text).replace("|", "\\|").replace("\n", " ")


def summary(report):
    meta, ranked = report["meta"], report["clusters"]
    lines = [
        "# POZ2 parity drift: summary", "",
        f"Made {meta['generated']} from game build {meta['game_build'] or 'unknown'} and POZ2 commit "
        f"`{meta['poz2_commit']}` ({meta['poz2_uncommitted_files']} uncommitted files under `crates/`).", "",
        f"{meta['findings']} findings in {len(ranked)} root causes, out of {meta['fields']} retail fields on "
        f"{meta['reachable_blueprints']} blueprints a multiplayer match can reach.", "",
        "| Fix class | Meaning | Root causes | Findings |", "| --- | --- | ---: | ---: |"]
    for key, meaning in FIX.items():
        lines.append(f"| {key} | {meaning} | {meta['clusters_by_fix_class'][key]} | {meta['findings_by_fix_class'][key]} |")
    lines += ["", f"## Top {min(TOP, len(ranked))} root causes", "",
              "Priority is exposure x severity x confidence, raised by how many blueprints it touches.", "",
              "| # | Root cause | Fix | Exposure | Findings | Most affected | Priority |",
              "| ---: | --- | :---: | --- | ---: | ---: | ---: |"]
    for cluster in ranked[:TOP]:
        lines.append(f"| {cluster['rank']} | {_cell(cluster['title'])} (`{cluster['id']}`) | {cluster['fix_class']} | "
                     f"{cluster['exposure']} | {cluster['findings']} | {cluster['affected']} | {cluster['priority']:.2f} |")
    lines += ["", "## What each one says", ""]
    for cluster in ranked[:TOP]:
        lines.append(f"{cluster['rank']}. **{cluster['title']}** ({cluster['fix_class']})")
        lines += [f"   - {lead['statement']} `{lead['id']}`" for lead in cluster["leads"]]
    safe = [cluster for cluster in ranked if cluster["fix_class"] == "S"]
    lines += ["", "## Everything marked safe to fix", ""]
    lines += [f"- #{cluster['rank']} {cluster['title']} (`{cluster['id']}`): {cluster['findings']} finding{'' if cluster['findings'] == 1 else 's'}. "
              f"{cluster['leads'][0]['statement']}" for cluster in safe]
    lines += ["", "## Building blocks no code names", ""]
    for folder, rows in report["interpreters"].items():
        absent = [row for row in rows if not (row["named_in"] or row["looks_only"] or row["wraps_others"])]
        lines.append(f"- `{folder}`: {len(absent)} of {len(rows)} types in play. Most used: "
                     + (", ".join(f"`{row['type'].split(chr(92))[-1][:-4]}` ({row['uses']})" for row in absent[:8]) or "none") + ".")
    checked = [table for table in report["tables"] if not table["error"]]
    clean = [table for table in checked if not (table["stale"] or table["missing"] or table["extra"])]
    lines += ["", "## Embedded tables", "",
              f"{len(checked)} tables re-derived from the archive; {len(clean)} match in full. The others:", "",
              "| Table | Rows | Stale | Missing | Extra |", "| --- | ---: | ---: | ---: | ---: |"]
    for table in checked:
        if table not in clean:
            lines.append(f"| `{table['table']}` ({table['crate']}) | {table['rows']} | {table['stale']} | "
                         f"{table['missing']} | {table['extra']} |")
    if meta["notes"]:
        lines += ["", "## Checks that need attention", ""] + [f"- {note}" for note in meta["notes"]]
    lines += ["", "The full list is in `drift-report.html` (searchable) and `drift-report.json`.",
              "A finding is a difference in data, not proof of a wrong result in play: findings marked 0.4 or 0.6 "
              "confidence need a look at the code or a retail test first.", ""]
    return "\n".join(lines)


def write(report):
    folder = output_dir()
    folder.mkdir(parents=True, exist_ok=True)
    text = json.dumps(report, indent=1, ensure_ascii=False, default=str)
    page = TEMPLATE.read_text(encoding="utf-8").replace(
        "/*REPORT*/null", json.dumps(report, ensure_ascii=False, default=str, separators=(",", ":")).replace("<", "\\u003c"))
    outputs = {"drift-report.json": text + "\n", "drift-report.html": page, "drift-summary.md": summary(report)}
    paths = []
    for name, body in outputs.items():
        path = folder / name
        partial = path.with_suffix(path.suffix + ".partial")
        partial.write_text(body, encoding="utf-8")
        partial.replace(path)
        paths.append(path)
    return paths
