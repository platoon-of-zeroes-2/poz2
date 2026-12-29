#!/usr/bin/env bash
# Public-export hygiene check (Milestone 76, BUG-433).
#
#   scripts/public-hygiene-check.sh [--quiet]
#
# Before the repository goes public, every file git would publish must be free of:
#   1. personal identifiers, private host names, LAN addresses and home-folder paths
#      (the workstation user name, the private domain, private LAN ranges, home folders);
#   2. copyrighted Relic game files, by extension: .sga .rgd .rgm .rga .rgo .sgb .ucs
#      .gfx .smf .bsc (the game is read live from the player's own Steam copy, never
#      stored here).
#
# "Every file git would publish" is every tracked file plus every untracked file that is
# not ignored (so new files are checked before they are added). Binary files are searched
# too. A violation prints the file, the line and the rule, never the matching text.
#
# Exit status: 0 when clean, 1 with violations, 2 on usage or environment errors.
# CI runs it first in .github/workflows/release.yml.
set -euo pipefail

QUIET=0
case "${1:-}" in
    "") ;;
    --quiet) QUIET=1 ;;
    -h|--help) sed -n '2,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "public-hygiene-check: unknown option $1" >&2; exit 2 ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || { echo "public-hygiene-check: not a git work tree" >&2; exit 2; }

# The patterns are assembled from pieces so this script never matches itself.
USER_RE="jw""olf"
DOMAIN_RE="wolf""-ops""\\.com"
LAN_RE="192""\\.168\\."
HOME_RE="/ho""me/"
INFRA_RE="prox""mox|pct"" exec"
LEGACY_CACHE_RE="open""coh2-de""compile|de""compile[-_ ]cache"
HEX_SYM_RE="FUN""_[0-9a-fA-F]{6}|_?DAT""_[0-9a-fA-F]{6}"
LEGACY_BRAND_RE="open""coh2"
RELIC_EXT_RE='\.(sga|rgd|rgm|rga|rgo|sgb|ucs|gfx|smf|bsc)$'

declare -a RULES=(
    "personal user name|$USER_RE|-i"
    "private domain|$DOMAIN_RE|-i"
    "LAN address|$LAN_RE|"
    "home-folder path|$HOME_RE|"
    "private host/infra reference|$INFRA_RE|-i"
    "misleading legacy cache name|$LEGACY_CACHE_RE|-i"
    "legacy hex symbol label|$HEX_SYM_RE|"
)

violations=0
report() {
    violations=$((violations + 1))
    printf '  %s\n' "$1"
}

mapfile -d '' FILES < <(git ls-files -z --cached --others --exclude-standard)
checked=0
for f in "${FILES[@]}"; do
    [[ -f "$f" ]] || continue # deleted in the work tree
    checked=$((checked + 1))
    lower="${f,,}"
    if [[ "$lower" =~ $RELIC_EXT_RE ]]; then
        report "$f: copyrighted Relic game file (${BASH_REMATCH[0]})"
    fi
    if [[ "$lower" == *"$USER_RE"* ]]; then
        report "$f: personal user name in the file name"
    fi
    for rule in "${RULES[@]}"; do
        IFS='|' read -r name re flags <<< "$rule"
        # -a: search binary files as text; -n: line numbers; -o is not used, so the
        # matching text is never printed.
        while IFS= read -r line; do
            [[ -n "$line" ]] && report "$f:$line: $name"
        done < <(grep -a -n -E $flags -e "$re" -- "$f" 2>/dev/null | cut -d: -f1 || true)
    done
    # Public docs and systemd deploy units must never carry pre-rebrand names.
    case "$f" in
        README.md|*/README.md|crates/*/deploy/*|docs/*)
            while IFS= read -r line; do
                [[ -n "$line" ]] && report "$f:$line: legacy pre-rebrand name in public doc/deploy file"
            done < <(grep -a -n -i -E -e "$LEGACY_BRAND_RE" -- "$f" 2>/dev/null | cut -d: -f1 || true)
            ;;
    esac
done

if [[ $violations -gt 0 ]]; then
    echo "public-hygiene-check: $violations violation(s) in $checked file(s); fix them before publishing." >&2
    exit 1
fi
[[ $QUIET -eq 1 ]] || echo "public-hygiene-check: OK, $checked file(s) clean (no personal data, private hosts, LAN addresses, home paths or Relic game files)."
exit 0
