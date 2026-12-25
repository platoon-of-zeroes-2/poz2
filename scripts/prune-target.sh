#!/usr/bin/env bash
# Reclaim stale debug build artifacts from target/ between milestones.
# Keeps everything modified within the last MAX_AGE_HOURS (default: 12h) and
# leaves target/release + cross-compilation caches intact.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="$ROOT/target"
MAX_AGE_MIN="${1:-720}"

[[ -d "$TARGET/debug" ]] || exit 0
before="$(du -sh "$TARGET" 2>/dev/null | awk '{print $1}')"
for sub in incremental deps; do
    if [[ -d "$TARGET/debug/$sub" ]]; then
        find "$TARGET/debug/$sub" -mindepth 1 -maxdepth 1 -mmin +"$MAX_AGE_MIN" -exec rm -rf {} +
    fi
done
after="$(du -sh "$TARGET" 2>/dev/null | awk '{print $1}')"
echo "prune-target: $TARGET $before -> $after (pruned debug entries older than ${MAX_AGE_MIN}m)"
