#!/usr/bin/env python3
"""Side-by-side retail CoH2 vs POZ2 capture sheet.

Reads shots_manifest.json, checks the PNGs under the capture root, and writes
a dark HTML gallery. Standard library only. Missing shots are a checklist, not
a crash: the process exits 0 unless the manifest or the report path is unusable.
"""

import argparse
import html
import json
import sys
from datetime import datetime
from pathlib import Path
from urllib.parse import quote

REFERENCE_SIZE = (3840, 2160)
SOURCES = ("retail", "poz2")
REQUIRED_FIELDS = ("id", "filename", "description", "features", "camera", "selection")


def image_size(path):
    """Return (width, height) for a PNG or JPEG, or None when the file is not one."""
    try:
        data = path.read_bytes()
    except OSError:
        return None
    if len(data) >= 24 and data.startswith(b"\x89PNG\r\n\x1a\n"):
        width = int.from_bytes(data[16:20], "big")
        height = int.from_bytes(data[20:24], "big")
        if width > 0 and height > 0:
            return width, height
        return None
    if not data.startswith(b"\xff\xd8"):
        return None
    index = 2
    limit = len(data)
    while index + 9 < limit:
        if data[index] != 0xFF:
            index += 1
            continue
        marker = data[index + 1]
        if marker in (0xC0, 0xC1, 0xC2):
            height = int.from_bytes(data[index + 5 : index + 7], "big")
            width = int.from_bytes(data[index + 7 : index + 9], "big")
            if width > 0 and height > 0:
                return width, height
            return None
        if marker in (0xD8, 0xD9):
            index += 2
            continue
        if index + 4 > limit:
            break
        segment = int.from_bytes(data[index + 2 : index + 4], "big")
        if segment < 2:
            break
        index += 2 + segment
    return None


def load_manifest(path):
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except OSError as exc:
        raise SystemExit("Could not read manifest %s: %s" % (path, exc))
    except json.JSONDecodeError as exc:
        raise SystemExit("Manifest is not valid JSON (%s): %s" % (path, exc))
    if not isinstance(data, dict) or not isinstance(data.get("shots"), list):
        raise SystemExit("Manifest %s needs a shots array." % path)
    shots = []
    seen = set()
    for index, shot in enumerate(data["shots"], start=1):
        if not isinstance(shot, dict):
            raise SystemExit("Shot %d is not an object." % index)
        for field in REQUIRED_FIELDS:
            if field not in shot:
                raise SystemExit("Shot %d is missing %s." % (index, field))
        if not isinstance(shot["features"], list) or not shot["features"]:
            raise SystemExit("Shot %s needs a features list." % shot.get("id"))
        filename = shot["filename"]
        if filename in seen:
            raise SystemExit("Duplicate filename %s." % filename)
        seen.add(filename)
        shots.append(shot)
    if not shots:
        raise SystemExit("Manifest has no shots.")
    data["shots"] = shots
    return data


def inspect_source(root, filename):
    path = root / filename
    if not path.is_file():
        return {
            "state": "missing",
            "label": "missing",
            "width": None,
            "height": None,
            "path": path,
        }
    size = image_size(path)
    if size is None:
        return {
            "state": "bad",
            "label": "not a PNG or JPEG",
            "width": None,
            "height": None,
            "path": path,
        }
    width, height = size
    label = "%d x %d" % (width, height)
    if (width, height) != REFERENCE_SIZE:
        label += " (not 4K)"
    return {
        "state": "ok",
        "label": label,
        "width": width,
        "height": height,
        "path": path,
    }


def shot_rows(manifest, root):
    rows = []
    for shot in sorted(manifest["shots"], key=lambda item: item["id"]):
        sides = {}
        for source in SOURCES:
            sides[source] = inspect_source(root / source, shot["filename"])
        retail = sides["retail"]
        opencoh = sides["poz2"]
        notes = []
        if retail["state"] == "ok" and opencoh["state"] == "ok":
            if (retail["width"], retail["height"]) != (opencoh["width"], opencoh["height"]):
                notes.append("sizes differ")
        rows.append({"shot": shot, "sides": sides, "notes": notes})
    return rows


def esc(value):
    return html.escape(str(value), quote=True)


def side_html(source, filename, info):
    title = "Retail CoH2" if source == "retail" else "POZ2"
    if info["state"] == "missing":
        body = '<div class="missing">Missing<br><code>%s</code></div>' % esc(
            "%s/%s" % (source, filename)
        )
    elif info["state"] == "bad":
        body = '<div class="missing">Unreadable<br><code>%s</code></div>' % esc(filename)
    else:
        relative = quote(source) + "/" + quote(filename)
        body = '<img src="%s" alt="%s %s">' % (esc(relative), esc(title), esc(filename))
    return (
        '<figure class="side">'
        "<figcaption>%s</figcaption>%s"
        '<p class="size">%s</p>'
        "</figure>"
    ) % (esc(title), body, esc(info["label"]))


def render_report(manifest, root, rows):
    present = {source: 0 for source in SOURCES}
    warnings = 0
    for row in rows:
        for source in SOURCES:
            info = row["sides"][source]
            if info["state"] == "ok":
                present[source] += 1
            else:
                warnings += 1
        if row["notes"]:
            warnings += 1

    checklist = []
    for row in rows:
        shot = row["shot"]
        flags = []
        for source in SOURCES:
            state = row["sides"][source]["state"]
            flags.append("%s %s" % (source, "ready" if state == "ok" else state))
        checklist.append(
            '<li><a href="#shot-%s">%s</a> %s</li>'
            % (esc(shot["id"]), esc(shot["filename"]), esc(" · ".join(flags)))
        )

    sections = []
    for row in rows:
        shot = row["shot"]
        features = "".join("<li>%s</li>" % esc(feature) for feature in shot["features"])
        note = ""
        if row["notes"]:
            note = '<p class="warn">%s</p>' % esc(", ".join(row["notes"]))
        figures = "".join(
            side_html(source, shot["filename"], row["sides"][source]) for source in SOURCES
        )
        sections.append(
            """
            <section class="shot" id="shot-%s">
              <header>
                <h2>%s <span>%s</span></h2>
                <p>%s</p>
                %s
              </header>
              <div class="pair">%s</div>
              <div class="meta">
                <p><strong>Camera.</strong> %s</p>
                <p><strong>Selection.</strong> %s</p>
                <ul>%s</ul>
              </div>
            </section>
            """
            % (
                esc(shot["id"]),
                esc(shot["filename"]),
                esc(shot["title"]),
                esc(shot["description"]),
                note,
                figures,
                esc(shot["camera"]),
                esc(shot["selection"]),
                features,
            )
        )

    generated = datetime.now().astimezone().isoformat(timespec="seconds")
    total = len(rows)
    return """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>CoH2 reference — retail vs POZ2</title>
<style>
  :root {
    color-scheme: dark;
    --bg: #121410;
    --card: #1c1f1a;
    --ink: #e7e4d8;
    --muted: #a3a89a;
    --line: #34382f;
    --brass: #e0c27a;
    --bad: #e0a090;
    --ok: #b7d39a;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    background: var(--bg);
    color: var(--ink);
    font: 16px/1.45 "Segoe UI", "Source Sans 3", sans-serif;
  }
  header.top, main { width: min(1400px, calc(100%% - 32px)); margin: 0 auto; }
  header.top { padding: 28px 0 8px; }
  h1 { font-size: 28px; font-weight: 650; margin: 0 0 8px; }
  h1 span { color: var(--brass); }
  .lede, .foot { color: var(--muted); }
  .counts { display: flex; flex-wrap: wrap; gap: 12px; margin: 16px 0; }
  .counts div {
    background: var(--card);
    border: 1px solid var(--line);
    padding: 10px 14px;
    min-width: 140px;
  }
  .counts strong { display: block; font-size: 20px; color: var(--brass); }
  .checklist { columns: 2; padding-left: 18px; }
  .checklist a { color: var(--brass); }
  .shot {
    background: var(--card);
    border: 1px solid var(--line);
    margin: 18px 0;
    padding: 16px 16px 8px;
  }
  .shot h2 { font-size: 18px; margin: 0 0 8px; }
  .shot h2 span { color: var(--muted); font-weight: 500; }
  .pair { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  figure { margin: 0; background: #0c0e0b; border: 1px solid var(--line); }
  figcaption { padding: 8px 10px; color: var(--brass); font-size: 13px; letter-spacing: 0.04em; }
  img { display: block; width: 100%%; height: auto; background: #000; }
  .missing {
    min-height: 180px;
    display: grid;
    place-items: center;
    text-align: center;
    color: var(--bad);
    padding: 24px;
  }
  .size, .meta, .warn { color: var(--muted); font-size: 14px; }
  .size { margin: 0; padding: 8px 10px 10px; }
  .warn { color: var(--bad); }
  .meta strong { color: var(--ink); }
  code { color: var(--ink); }
  @media (max-width: 900px) {
    .pair, .checklist { columns: 1; grid-template-columns: 1fr; }
  }
</style>
</head>
<body>
<header class="top">
  <h1>CoH2 reference <span>retail vs POZ2</span></h1>
  <p class="lede">%s · %d shots · left is retail, right is POZ2. 4K is %d×%d.</p>
  <div class="counts">
    <div><strong>%d / %d</strong>retail</div>
    <div><strong>%d / %d</strong>POZ2</div>
    <div><strong>%d</strong>gaps and mismatches</div>
  </div>
  <h2>Checklist</h2>
  <ul class="checklist">
    %s
  </ul>
</header>
<main>
%s
<p class="foot">Generated %s. Images are read from the retail and poz2 folders next to this file.</p>
</main>
</body>
</html>
""" % (
        esc(root),
        total,
        REFERENCE_SIZE[0],
        REFERENCE_SIZE[1],
        present["retail"],
        total,
        present["poz2"],
        total,
        warnings,
        "\n    ".join(checklist),
        "\n".join(sections),
        esc(generated),
    )


def print_summary(manifest, root, rows, report, dry_run):
    total = len(rows)
    print("POZ2 capture comparison%s" % (" (dry run)" if dry_run else ""))
    print("manifest: %s (%d shots)" % (manifest, total))
    print("root: %s" % root)
    for source in SOURCES:
        ready = sum(1 for row in rows if row["sides"][source]["state"] == "ok")
        print("%s present: %d/%d" % (source, ready, total))
    for row in rows:
        shot = row["shot"]
        bits = []
        for source in SOURCES:
            info = row["sides"][source]
            if info["state"] == "ok":
                bits.append("%s %s" % (source, info["label"]))
            else:
                bits.append("%s %s" % (source, info["label"]))
        extra = (" | " + ", ".join(row["notes"])) if row["notes"] else ""
        print("  %s  %s" % (shot["filename"], " ; ".join(bits) + extra))
    if dry_run:
        print("report: not written (%s)" % report)
    else:
        print("report: %s" % report)


def default_root(manifest):
    raw = manifest.get("capture_root") or "~/data-home/ai-data/opencoh2-captures"
    return Path(raw).expanduser().resolve()


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="print the checklist and do not write report.html",
    )
    parser.add_argument("--manifest", type=Path, default=None)
    parser.add_argument("--root", type=Path, default=None)
    parser.add_argument("--report", type=Path, default=None)
    return parser.parse_args(argv)


def main(argv):
    args = parse_args(argv)
    script_dir = Path(__file__).resolve().parent
    manifest_path = (args.manifest or (script_dir / "shots_manifest.json")).expanduser().resolve()
    if not manifest_path.is_file():
        print("Manifest not found: %s" % manifest_path, file=sys.stderr)
        return 2
    manifest = load_manifest(manifest_path)
    root = args.root.expanduser().resolve() if args.root else default_root(manifest)
    report = args.report.expanduser().resolve() if args.report else root / "report.html"
    rows = shot_rows(manifest, root)
    print_summary(manifest_path, root, rows, report, args.dry_run)
    if args.dry_run:
        return 0
    try:
        report.parent.mkdir(parents=True, exist_ok=True)
        report.write_text(render_report(manifest, root, rows), encoding="utf-8")
    except OSError as exc:
        print("Could not write %s: %s" % (report, exc), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
