# Parity engine, layer 1

Compares POZ2's source with the data of an installed copy of *Company of Heroes 2* and lists where
they differ, most important first. It only reads: it never changes POZ2 code and never needs a
build. Python 3.11 or newer, no packages.

```bash
tools/parity-engine/parity_audit.py run                       # all checks, about a minute
tools/parity-engine/parity_audit.py field-search point_blank  # where retail keeps something
tools/parity-engine/parity_audit.py explain <finding id>      # one finding in full
tools/parity-engine/parity_audit.py ledger --check            # is the field ledger up to date
tools/parity-engine/parity_audit.py ledger --write            # update it
```

The game is found through Steam's library list; set `COH2_DIR` if it lives elsewhere. Reports and
the cache go to `~/data-home/ai-data/poz2-parity/`, or `POZ2_PARITY_DIR`. They hold retail values,
so a folder inside the repository is refused.

| Report | For |
| --- | --- |
| `drift-summary.md` | the top 30 root causes on one page |
| `drift-report.html` | every finding, searchable, grouped by fix class and root cause |
| `drift-report.json` | the same for tools |

## What it checks

1. **Coverage.** Every field that differs between blueprints a multiplayer match can reach, and that
   nothing in POZ2 reads.
2. **Structure.** Shapes POZ2 flattens or decides by name: upgrade requirement trees, abilities aimed
   with a direction, vehicle hardpoints and weapon swaps, map props, shared recharge, capture speed,
   crush class, suppression, target choice, the global tuning file, and unit text.
3. **Tables.** Each embedded `RETAIL_*` table derived again from the archive: stale, missing and
   extra rows.
4. **Building blocks.** The action, requirement and modifier types that no code names, by use.

## How findings are ranked

`score = exposure x severity x confidence`. Exposure is how likely a match meets the blueprint (core
roster, commander unit, map prop, other). Confidence is 1.0 for a value that differs, 0.6 for a
field nothing reads, 0.4 for a suspicion. Root causes are ordered by their best score, raised by how
many blueprints they touch.

Fix classes: **S** safe to fix unattended, **M** fix and flag for review, **H** report only.

"Nothing reads it" is judged from the source text: a file that opens blueprints and names the key
next to its parent counts as a reader. That can be wrong both ways, so check the code before a fix.
Fields found this way are `candidate_consumed` in the ledger until access tracing in the running
game marks them `consumed` with `by = "trace"`.

## Files

| File | Holds |
| --- | --- |
| `retail_model.py` | archive, attribute and string file readers, with a cache |
| `graph.py` | which blueprints a multiplayer match can reach, and how |
| `poz2_source.py` | reads tables, constants and functions out of the Rust source |
| `ledger.py` | the field ledger |
| `tables.py` | how each embedded table follows from the archive |
| `checks.py` | the four checks |
| `report.py`, `dashboard.html` | ranking and output |
| `../../parity/field-ledger.toml` | every field and what POZ2 does with it; no values |
| `../../parity/rules/*.toml` | root causes, ledger rules, table rules, structure rules |

Lines of the ledger with `by = "hand"` stay as they are; the rest follow `rules/ledger.toml`. Lines with
`test` name a test that compares the field, so POZ2 may hold a typed copy of it. A `[[covered]]` rule
in `rules/structure.toml` stops a finding POZ2 already answers in another way; it names the code that
does, and counts only while that code exists.

When code named in `rules/structure.toml` is renamed, `run` prints an `attention:` line. Update the rule
in the same change.
