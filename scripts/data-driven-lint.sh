#!/usr/bin/env bash
# Advisory check for the "Data-Driven First" rules in AGENTS.md.
#
#   scripts/data-driven-lint.sh                  added Rust lines, work tree against HEAD
#   scripts/data-driven-lint.sh --base REF       added Rust lines since the branch left REF
#   scripts/data-driven-lint.sh --diff FILE      a saved diff ("-" reads standard input)
#   scripts/data-driven-lint.sh --all            every line of the three crates
#   scripts/data-driven-lint.sh PATH...          every line of these files
#   --strict                                     exit 1 when something is found
#
# It looks at crates/poz2-sim, crates/poz2-render and crates/poz2-map, tests excluded, for:
#   retail-number   a number typed in with a comment that begins "Retail" beside or above
#                   it (rule 2)
#   name-match      contains/starts_with/ends_with on a blueprint or weapon name (rule 3)
#   role-key        (Faction, SquadRole) keys, and SquadRole matches in stat, text and
#                   audio helpers (rule 3)
#   english-text    English unit descriptions outside interface code (rule 7)
#
# A line that is right as it is takes `// data-driven-ok: <reason>` on it or above it.
# Without --strict the exit status is 0 whatever it finds: before 1.0 it only advises.
# Input it cannot read exits 2.
set -euo pipefail

ROOT="$(cd "$(dirname "$(readlink -f -- "${BASH_SOURCE[0]}")")/.." && pwd)"
STRICT=0
MODE=work
VALUE=""
PATHS=()
while (($#)); do
    case "$1" in
        --strict) STRICT=1 ;;
        --all) MODE=all ;;
        --base | --diff)
            (($# > 1)) || { echo "data-driven-lint: $1 needs a value" >&2; exit 2; }
            MODE="${1#--}"
            VALUE="$2"
            shift
            ;;
        -h | --help) sed -n '2,/^set /{/^set /d;s/^# \{0,1\}//;p}' "${BASH_SOURCE[0]}"; exit 0 ;;
        -*) echo "data-driven-lint: unknown option $1" >&2; exit 2 ;;
        *) MODE=paths; PATHS+=("$(realpath -m -- "$1")") ;;
    esac
    shift
done
if ! command -v python3 >/dev/null; then
    echo "data-driven-lint: python3 not found, nothing checked" >&2
    exit "$STRICT"
fi
if [[ "$MODE" == diff ]]; then
    if [[ "$VALUE" == - ]]; then
        VALUE="$(mktemp)"
        trap 'rm -f "$VALUE"' EXIT
        cat >"$VALUE"
    fi
    [[ -f "$VALUE" && -r "$VALUE" ]] || { echo "data-driven-lint: no such diff file: $VALUE" >&2; exit 2; }
    VALUE="$(realpath -- "$VALUE")"
fi

export PYTHONDONTWRITEBYTECODE=1
python3 - "$ROOT" "$STRICT" "$MODE" "$VALUE" "${PATHS[@]}" <<'PYTHON'
import re
import subprocess
import sys
from pathlib import Path

root, strict, mode, value = Path(sys.argv[1]), sys.argv[2] == "1", sys.argv[3], sys.argv[4]
CRATES = ("crates/poz2-sim/", "crates/poz2-render/", "crates/poz2-map/")
TEST_FILE = re.compile(r"(^|/)tests?/|_tests?\.rs$|/tests?\.rs$|/benches/|_audit\.rs$|"
                       r"/(test_pictures|prop_shots|move_probe)\.rs$")
# Files that are interface all through: their English is POZ2's own.
CHROME = re.compile(r"/(gui|lobby|menu|settings|tutorial|options|hud|party|player_cards|replay|input|main|"
                    r"ai_ladder|ai_personas|ai_elite|tactical_lab)\w*(/|\.rs$)")
DATA_HELPER = re.compile(r"stat|cost|health|_hp|text|name|help|desc|brief|label|audio|sound|voice|speech|icon|portrait")

RETAIL_NOTE = re.compile(r"//[/!]?\s*(?:live\s+)?retail\b", re.I)
NUMBER = re.compile(r"(?<![\w.\"])-?\d[\d_]*(?:\.\d+)?(?:_?[fiu]\d+)?(?![\w\"])")
HOLDS_VALUE = re.compile(r"\b(?:const|static|let)\b|=>|[=:(,]\s*-?\d|^\s*-?\d")
NAME_MATCH = re.compile(r"([\w.()]*)\.(contains|starts_with|ends_with)\(\s*\"([A-Za-z0-9_\-/ .]{3,})\"")
FILE_NAME = re.compile(r"^data/|\.[a-z][a-z0-9]{1,4}$", re.I)
LIST_MATCH = re.compile(r"\.any\(\|&?(\w+)\|\s*&?([\w.]+)\.(?:contains|starts_with|ends_with)\(\s*\*?\1\b")
STEM_NAME = re.compile(r"stem|sbps|ebps|squad|blueprint|\bbp\b|weapon|retail|ability|upgrade|display_name|\bfile\b|\bkey\b|\bname\b|\blow(er)?\b|\bs\b|\bn\b|\bp\b")
ROLE_KEY = re.compile(r"\(\s*(?:\w+::)*Faction::\w+\s*,\s*(?:\w+::)*SquadRole::\w+")
ROLE_ARM = re.compile(r"(?:\w+::)*SquadRole::\w+[^;]*=>")
ROLE_MATCH = re.compile(r"match\s[^{]*\brole\b[^{]*\{")
TEXT = re.compile(r'"((?:[^"\\]|\\.)*)"')
TEXT_FIELD = re.compile(r"\b(help_text|brief_text|extra_text|description|flavor\w*|tooltip)\b\s*[:=]")
UNIT_WORD = re.compile(r"\b(infantry|squad|tank|mortar|half-?track|vehicle|artillery|howitzer|sniper|machine gun|"
                       r"anti-(?:tank|air|infantry)|armou?r(?:ed)?|grenadiers?|engineers?|rifle(?:men|s)?|gun|crew)\b", re.I)
NOT_SHOWN = re.compile(r"\b(?:expect|panic!|assert\w*!|unreachable!|todo!|\w*log!|trace!|debug!|info!|warn!|error!|"
                       r"e?println!|reason\s*=|with_context|context|bail!|anyhow!)")
ALLOWED = "data-driven-ok:"

ADVICE = {
    "retail-number": "a retail number is typed in; read the field, or generate the table (rule 2)",
    "name-match": "decides by part of a blueprint name; key by the full retail stem or read the field (rule 3)",
    "role-key": "keys a stat, text or sound by army and role; key by retail stem (rule 3)",
    "english-text": "English unit text; take it from the game's string file by id (rule 7)",
}


def refuse(message):
    print(f"data-driven-lint: {message}", file=sys.stderr)
    sys.exit(2)


def git(*args):
    done = subprocess.run(["git", "--no-optional-locks", "-c", "core.quotepath=off", "-C", str(root), *args], capture_output=True, text=True, errors="replace")
    if done.returncode:
        refuse(f"git {args[0]} failed: {done.stderr.strip() or 'no common commit'}")
    return done.stdout


def wanted(name):
    return name.startswith(CRATES) and name.endswith(".rs") and not TEST_FILE.search(name)


def added(diff):
    """{file: {line number: text}} of the lines a diff adds."""
    out, name, line, left = {}, None, 0, 0
    for text in diff.split("\n"):
        text = text.removesuffix("\r")
        hunk = re.match(r"@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", text)
        if hunk:
            line, left = int(hunk.group(2)), int(hunk.group(3) or 1)
        elif left <= 0 and text.startswith("+++ "):
            path = text[4:].split("\t")[0].strip('"')
            name = path[2:] if path.startswith("b/") else path
        elif left > 0 and text.startswith("+"):
            if name and wanted(name):
                out.setdefault(name, {})[line] = text[1:]
            line, left = line + 1, left - 1
        elif left > 0 and (not text or text.startswith(" ")):
            line, left = line + 1, left - 1
    return out


def whole(path):
    return dict(enumerate(path.read_text(encoding="utf-8", errors="replace").split("\n"), 1))


def collect():
    if mode == "all":
        files = [path for crate in CRATES for path in sorted((root / crate).rglob("*.rs"))]
        return {str(path.relative_to(root)): whole(path) for path in files if wanted(str(path.relative_to(root)))}
    if mode == "paths":
        out = {}
        for path in map(Path, sys.argv[5:]):
            if not path.is_file():
                refuse(f"no such file: {path}")
            out[str(path.relative_to(root)) if path.is_relative_to(root) else str(path)] = whole(path)
        return out
    if mode == "diff":
        return added(Path(value).read_text(encoding="utf-8", errors="replace"))
    base = git("merge-base", value, "HEAD").strip() if mode == "base" else "HEAD"
    out = added(git("diff", "--no-ext-diff", "--no-color", "--unified=0", "--src-prefix=a/", "--dst-prefix=b/", base, "--", *CRATES))
    for name in git("ls-files", "--others", "--exclude-standard", "--", *CRATES).splitlines():
        if wanted(name) and (root / name).is_file():
            out[name] = whole(root / name)
    return out


RAW = re.compile(r'\br(#+)".*?"\1')
CHAR = re.compile(r"'(?:\\.|[^\\'])'")


def split_comment(text):
    """(code, comment) of one line, minding strings."""
    text = CHAR.sub("' '", RAW.sub('""', text))
    quoted = False
    index = 0
    while index < len(text):
        char = text[index]
        if quoted and char == "\\":
            index += 1
        elif char == '"':
            quoted = not quoted
        elif not quoted and text.startswith("//", index):
            return text[:index], text[index:]
        index += 1
    return text, ""


def surroundings(name, lines):
    """The file as it is now if it holds these lines, so a hunk is read in context."""
    path = root / name
    if path.is_file():
        full = whole(path)
        if all(full.get(number) == text for number, text in lines.items()):
            return full
    return lines


def test_lines(full):
    """Lines inside `#[cfg(test)] mod ... { }`."""
    out, order, index = set(), sorted(full), 0
    while index < len(order):
        if full[order[index]].strip().startswith("#[cfg(test)]"):
            depth, opened = 0, False
            while index < len(order):
                code = TEXT.sub('""', split_comment(full[order[index]])[0])
                out.add(order[index])
                depth += code.count("{") - code.count("}")
                opened = opened or "{" in code
                if (opened and depth <= 0) or (not opened and code.rstrip().endswith(";")):
                    break
                index += 1
        index += 1
    return out


def check(name, lines):
    full = surroundings(name, lines)
    tests = test_lines(full)
    helper = ""
    findings = []
    numbers = sorted(full)
    for position, number in enumerate(numbers):
        text = full[number]
        function = re.search(r"\bfn\s+(\w+)", text)
        if function:
            helper = function.group(1)
        if number in tests:
            continue
        before = full.get(number - 1, "")
        if ALLOWED in text or (ALLOWED in before and before.strip().startswith("//")):
            continue
        code, comment = split_comment(text)
        bare = TEXT.sub('""', code)
        if RETAIL_NOTE.search(comment):
            target, where = bare, number
            if not code.strip():
                where = next((n for n in numbers[position + 1: position + 6]
                              if full[n].strip() and not full[n].strip().startswith(("//", "#["))), None)
                target = TEXT.sub('""', split_comment(full[where])[0]) if where else ""
                if where and ALLOWED in full[where]:
                    target = ""
            target = re.sub(r";\s*\d+\s*\]", "]", target)  # an array's length is not a value
            typed = [n for n in NUMBER.findall(target) if n.strip("-").rstrip("_fiu0123456789.") == "" and
                     re.sub(r"_?[fiu]\d+$", "", n).strip("-") not in ("0", "0.0", "1", "1.0")]
            if typed and (number in lines or where in lines) and HOLDS_VALUE.search(target) and not re.search(r"\bfn\s", target):
                findings.append((where, "retail-number"))
        if number not in lines or not code.strip():
            continue
        if any((STEM_NAME.search(m.group(1)) or "_" in m.group(3)) and not FILE_NAME.search(m.group(3))
               for m in NAME_MATCH.finditer(code)) or any(
                STEM_NAME.search(m.group(2)) for m in LIST_MATCH.finditer(code)):
            findings.append((number, "name-match"))
        arm = ROLE_ARM.search(code) or (ROLE_MATCH.search(code) and any(
            ROLE_ARM.search(full[n]) for n in numbers[position + 1: position + 4]))
        if ROLE_KEY.search(code) or (arm and DATA_HELPER.search(helper + " " + name.rsplit("/", 1)[-1])):
            findings.append((number, "role-key"))
        if not CHROME.search(name) and not NOT_SHOWN.search(code):
            for match in TEXT.finditer(code):
                words = match.group(1).split()
                if len(words) >= 4 and re.search(r"[A-Za-z]{3}", match.group(1)) and (
                        TEXT_FIELD.search(code[: match.start()]) or (len(words) >= 5 and UNIT_WORD.search(match.group(1)))):
                    findings.append((number, "english-text"))
                    break
    return sorted(set(findings))


scanned = collect()
counts = dict.fromkeys(ADVICE, 0)
for name, lines in sorted(scanned.items()):
    for number, rule in check(name, lines):
        counts[rule] += 1
        print(f"{name}:{number}: [{rule}] {ADVICE[rule]}")
total = sum(counts.values())
size = sum(map(len, scanned.values()))
print(f"data-driven-lint: {size} lines in {len(scanned)} file{'' if len(scanned) == 1 else 's'}, "
      + (", ".join(f"{count} {rule}" for rule, count in counts.items() if count) if total else "nothing found"))
if not size and mode in ("work", "base"):
    print("nothing to check" + ("; for a branch with commits use --base REF" if mode == "work" else ""))
if total and not strict:
    print("Advisory only. See \"Data-Driven First\" in AGENTS.md.")
sys.exit(1 if strict and total else 0)
PYTHON
