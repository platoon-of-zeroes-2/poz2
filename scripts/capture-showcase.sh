#!/usr/bin/env bash
# Photograph a real match for a release page.
#
#   scripts/capture-showcase.sh [--out DIR] [--map NAME] [--seed N] [--size WxH] [--window]
#
# The client plays an AI match on the map, finds its best moments and takes the pictures from
# the replay (crates/poz2-render/src/showcase_capture.rs): a tank duel, an artillery barrage,
# the caster HUD, an OKW firefight with the in-game HUD, the scorecard and its graphs, and a
# short clip of the duel when ffmpeg is there. MANIFEST.md lists them.
#
# Needs your own Company of Heroes 2 and a graphics card. With gamescope installed nothing
# appears on the desktop (--window shows it all the same). Sound is off, and settings and
# replays go to a throw-away folder, never to yours.
#
# The default folder is outputs/showcase in the main checkout. It holds game art: the script
# puts a .gitignore in it that keeps all of it out of git.
#
# POZ2_CLIENT=<file> uses that program instead of building one.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MAIN="$(dirname "$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)")"
OUT="$MAIN/outputs/showcase"
MAP="8p_redball_express"
SEED=7
SIZE="2560x1440"
WINDOW=0
while [ $# -gt 0 ]; do
    case "$1" in
        --out) OUT="${2:?--out needs a folder}"; shift 2 ;;
        --map) MAP="${2:?--map needs a name}"; shift 2 ;;
        --seed) SEED="${2:?--seed needs a number}"; shift 2 ;;
        --size) SIZE="${2:?--size needs WxH}"; shift 2 ;;
        --window) WINDOW=1; shift ;;
        -h|--help) sed -n '2,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "capture-showcase: unknown option $1" >&2; exit 2 ;;
    esac
done
[[ "$SIZE" =~ ^[0-9]+x[0-9]+$ ]] || { echo "capture-showcase: --size is WxH, not $SIZE" >&2; exit 2; }
W="${SIZE%x*}" H="${SIZE#*x}"

CLIENT="${POZ2_CLIENT:-}"
if [ -z "$CLIENT" ]; then
    (cd "$ROOT" && cargo build --release --bin poz2-client)
    CLIENT="${CARGO_TARGET_DIR:-$ROOT/target}/release/poz2-client"
fi

mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
echo '*' > "$OUT/.gitignore"
rm -rf "$OUT/frames" "$OUT"/0*.png "$OUT/01_tank_duel.mp4" "$OUT/shots.tsv" "$OUT/MANIFEST.md"

SETTINGS="$(mktemp -d)"
trap 'rm -rf "$SETTINGS"' EXIT
RUN=(env "POZ2_DATA_DIR=$SETTINGS" "XDG_CONFIG_HOME=$SETTINGS" ALSA_CONFIG_PATH=/dev/null
    "$CLIENT" --map "$MAP" --seed "$SEED" --width "$W" --height "$H" --capture-showcase "$OUT" --no-update)
if [ "$WINDOW" = 0 ] && command -v gamescope >/dev/null; then
    RUN=(gamescope --backend headless -W "$W" -H "$H" -w "$W" -h "$H" -- "${RUN[@]}")
fi
(cd "$ROOT" && "${RUN[@]}") 2>&1 | tee "$OUT/capture.log" | grep -a "^Showcase" || true
[ -s "$OUT/shots.tsv" ] || { echo "capture-showcase: no pictures; see $OUT/capture.log" >&2; exit 1; }

if [ -d "$OUT/frames" ] && command -v ffmpeg >/dev/null; then
    ffmpeg -y -loglevel error -framerate 30 -i "$OUT/frames/%04d.png" -vf scale=1920:-2 \
        -c:v libx264 -crf 19 -preset slow -pix_fmt yuv420p -movflags +faststart "$OUT/01_tank_duel.mp4"
fi
rm -rf "$OUT/frames"

# Width x height from a PNG's header.
png_size() { od -An -tu1 -j16 -N8 "$1" | awk '{print $1*16777216+$2*65536+$3*256+$4 "x" $5*16777216+$6*65536+$7*256+$8}'; }
{
    echo "# POZ2 showcase"
    echo
    echo "Taken by \`scripts/capture-showcase.sh --map $MAP --seed $SEED --size $SIZE\` with $("$CLIENT" --version | grep "^poz2-client")."
    echo "One AI match, saved as \`match.pz2rec\`. The pictures show the player's own copy of the game's art; this folder stays out of git."
    echo
    echo "| File | Shows | Match time | In view | Resolution | Size |"
    echo "| --- | --- | --- | --- | --- | --- |"
    while IFS=$'\t' read -r file title map clock seen; do
        echo "| \`$file\` | $title, $map | $clock | $seen | $(png_size "$OUT/$file") | $(($(stat -c %s "$OUT/$file") / 1024)) KiB |"
    done < <(sort "$OUT/shots.tsv")
    if [ -f "$OUT/01_tank_duel.mp4" ]; then
        echo "| \`01_tank_duel.mp4\` | The duel, moving, 30 frames a second | | | 1920 wide | $(($(stat -c %s "$OUT/01_tank_duel.mp4") / 1024)) KiB |"
    fi
} > "$OUT/MANIFEST.md"
rm -f "$OUT/shots.tsv"
cat "$OUT/MANIFEST.md"
