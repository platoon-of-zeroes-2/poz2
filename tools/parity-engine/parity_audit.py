#!/usr/bin/env python3
"""Compare POZ2 with the retail game's own data. Reports only; never changes POZ2 code.

    parity_audit.py run                    all checks; writes the three reports
    parity_audit.py field-search <term>    which retail field holds something
    parity_audit.py explain <id>           one finding from the last run in full
    parity_audit.py ledger --check         is parity/field-ledger.toml up to date
    parity_audit.py ledger --write         update it

Set COH2_DIR when the game is not in a Steam library this can find, and POZ2_PARITY_DIR
to write reports somewhere else than ~/data-home/ai-data/poz2-parity.
"""

import argparse
import json
import sys
import time
from collections import defaultdict

import ledger
from retail_model import Retail, RetailMissing, number, output_dir


def note(message):
    print(message, file=sys.stderr, flush=True)


def load(args):
    return Retail(refresh=args.refresh, log=note)


def inventory(retail):
    from graph import Graph
    from poz2_source import Source

    graph = Graph(retail)
    fields = ledger.inventory(retail, graph)
    source = Source()
    classifier = ledger.Classifier(source)
    entries, notes = ledger.update(fields, classifier, ledger.load(ledger.LEDGER))
    return graph, source, fields, entries, notes, classifier.readers


def run(args):
    import checks
    import report

    start = time.monotonic()
    retail = load(args)
    graph, source, fields, entries, notes, readers = inventory(retail)
    ctx = checks.Context(retail, graph, source, fields, entries, readers)
    checks.run(ctx)
    result = report.build(ctx, notes)
    paths = report.write(result)
    meta = result["meta"]
    print(f"{meta['findings']} findings in {len(result['clusters'])} root causes, {time.monotonic() - start:.0f} s")
    print("root causes: " + ", ".join(f"{key} {count}" for key, count in meta["clusters_by_fix_class"].items()))
    if meta["new_since_last_run"] or meta["gone_since_last_run"]:
        print(f"since the last run: {len(meta['new_since_last_run'])} new, {len(meta['gone_since_last_run'])} gone")
    for line in meta["notes"]:
        print(f"attention: {line}")
    stale = sum(len(notes[key]) for key in ("new", "gone", "lost_reader", "changed"))
    if stale:
        print(f"the field ledger is out of date in {stale} lines: parity_audit.py ledger --write")
    for path in paths:
        print(path)
    return 0


def field_search(args):
    terms = " ".join(args.term).lower().split()
    if not terms or args.limit < 1:
        note("field-search needs a word to look for and a limit of 1 or more")
        return 2
    retail = load(args)
    known = ledger.load(ledger.LEDGER)
    found = defaultdict(lambda: [set(), set()])
    for file in retail.paths():
        base = retail.category[file]
        for path, value in ledger.fields_of(retail.table(file), base):
            shown = path if path.startswith("@") else path[len(base) + 1:]
            low = shown.lower()
            if all(term in low for term in terms):
                files, values = found[(path, shown)]
                files.add(file)
                values.add(value)
    if not found:
        print(f"no retail field matches: {' '.join(terms)}")
        return 1
    ranked = sorted(found.items(), key=lambda item: (len(item[0][1]), item[0]))
    for (path, shown), (files, values) in ranked[: args.limit]:
        entry = known.get(path)
        texts = sorted(map(_show, values))
        more = f"  (and {len(files) - 1} more records)" if len(files) > 1 else ""
        print(f"{min(files)} -> {shown}{more}")
        print("    value: " + ", ".join(texts[:4]) + (f" and {len(texts) - 4} more" if len(texts) > 4 else ""))
        if entry:
            extra = entry.get("cluster") or entry.get("reason") or entry.get("reader") or entry.get("table") or ""
            print(f"    ledger: {entry['disposition']}" + (f" ({extra})" if extra else ""))
    if len(ranked) > args.limit:
        print(f"... {len(ranked) - args.limit} more fields; add a word or use --limit")
    return 0


def _show(value):
    return str(number(value)) if isinstance(value, float) else repr(value)


def explain(args):
    path = output_dir() / "drift-report.json"
    if not path.is_file():
        note("no report yet: parity_audit.py run")
        return 1
    wanted = args.id.lower()
    findings = json.loads(path.read_text(encoding="utf-8"))["findings"]
    hits = [f for f in findings if f["id"].lower() == wanted] or [f for f in findings if wanted in f["id"].lower()]
    if not hits:
        note(f"no finding matches {args.id}")
        return 1
    if len(hits) > 1:
        print("\n".join(f["id"] for f in hits))
        return 0
    print(json.dumps(hits[0], indent=2, ensure_ascii=False))
    return 0


def field_ledger(args):
    retail = load(args)
    _, _, _, entries, notes, _ = inventory(retail)
    for key, label in (("new", "new"), ("gone", "gone"), ("lost_reader", "no longer read"), ("changed", "changed")):
        for path in notes[key][: 0 if len(notes[key]) > 200 else 20]:
            print(f"{label}: {path}")
        if notes[key]:
            print(f"{len(notes[key])} {label}")
    if args.write:
        ledger.LEDGER.write_text(ledger.dump(entries), encoding="utf-8")
        print(f"wrote {len(entries)} fields")
        return 0
    stale = any(notes.values())
    print("the ledger is out of date" if stale else f"the ledger is up to date ({len(entries)} fields)")
    return 1 if stale and args.strict else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--refresh", action="store_true", help="read the archives again instead of the cache")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("run").set_defaults(do=run)
    search = commands.add_parser("field-search")
    search.add_argument("term", nargs="+", help="words that must all appear in the field path")
    search.add_argument("--limit", type=int, default=30)
    search.set_defaults(do=field_search)
    one = commands.add_parser("explain")
    one.add_argument("id")
    one.set_defaults(do=explain)
    book = commands.add_parser("ledger")
    mode = book.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true", help="the default: report only")
    book.add_argument("--strict", action="store_true", help="exit 1 when out of date")
    book.set_defaults(do=field_ledger)
    args = parser.parse_args()
    try:
        output_dir()
    except (RuntimeError, OSError) as error:
        note(str(error))
        return 2
    try:
        return args.do(args)
    except RetailMissing as error:
        note(str(error))
        return 2
    except BrokenPipeError:
        return 0


if __name__ == "__main__":
    sys.exit(main())
