#!/usr/bin/env bash
# Build the Linux release bundle of Platoon of Zeroes 2.
#
#   scripts/package-linux.sh [--skip-build] [--bin-dir dir] [--out-dir dir] [--dry-run]
#
# Writes dist/poz2-<version>-linux-x86_64.tar.gz and the folder it was packed from (dist/ is
# ignored by git), holding
#   poz2-client, poz2                 the game and its command line tools
#   platoon-of-zeroes-2.desktop       applications menu entry
#   platoon-of-zeroes-2.svg           icon, drawn for this project
#   install.sh                        installs for the current user
#   README-LINUX.txt, LICENSE
#   OFL-Barlow.txt                    licence of the fonts inside poz2-client
#
#   --skip-build   package the binaries that are already built
#   --bin-dir dir  take poz2-client and poz2 from dir; builds nothing
#   --out-dir dir  write to dir instead of dist/
#   --dry-run      build nothing and pack nothing: only assemble the folder, check it and
#                  list it. A binary that is not built yet is an empty stand-in
#
# No Company of Heroes 2 file is ever packaged: a file that is not on the list above, or has
# a game-data extension, fails the build. Friend bundles with a server address are made by
# scripts/package-friends.sh; docs/packaging.md tells the two apart.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$ROOT/dist"
BIN_DIR=""
SKIP_BUILD=0
DRY_RUN=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --skip-build) SKIP_BUILD=1; shift ;;
        --bin-dir) BIN_DIR="${2:?--bin-dir needs a folder}"; shift 2 ;;
        --out-dir) OUT_DIR="${2:?--out-dir needs a folder}"; shift 2 ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help) sed -n '2,24p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "package-linux: unknown option $1" >&2; exit 2 ;;
    esac
done

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n1)"
[[ -n "$VERSION" ]] || { echo "package-linux: no version in Cargo.toml" >&2; exit 1; }
NAME="poz2-$VERSION-linux-x86_64"
APP=platoon-of-zeroes-2
ALLOWED=(poz2-client poz2 "$APP.desktop" "$APP.svg" install.sh README-LINUX.txt LICENSE OFL-Barlow.txt)
FORBIDDEN_RE='\.(sga|rgd|sgb|rgt|rgm|rga|rgo|rec|dds|tga|wav|ogg|mp3|wem|smf|ucs|module|bnk|fda|gfx|lua|scar|bik|usm|ttf|png|jpg|dll)$'

if [[ -z "$BIN_DIR" ]]; then
    BIN_DIR="${CARGO_TARGET_DIR:-$ROOT/target}/release"
    if [[ $SKIP_BUILD -eq 0 && $DRY_RUN -eq 0 ]]; then
        echo "== Building Linux release binaries"
        # Without this the binaries carry the builder's home folder in their panic messages.
        (cd "$ROOT" && RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$ROOT=/poz2 --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo" \
            cargo build --release --bin poz2-client --bin poz2)
    fi
fi

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"
STAGE="$OUT_DIR/$NAME"
mkdir -p "$STAGE"
echo "== Staging $STAGE"
for bin in poz2-client poz2; do
    if [[ -f "$BIN_DIR/$bin" ]]; then
        install -m 0755 "$BIN_DIR/$bin" "$STAGE/$bin"
        strip "$STAGE/$bin" 2>/dev/null || true
        if grep -qaF "$HOME/" "$STAGE/$bin"; then
            echo "  WARNING: $bin holds paths of your home folder; do not publish it (docs/packaging.md)" >&2
        fi
    elif [[ $DRY_RUN -eq 1 ]]; then
        echo "  $bin is not built: an empty stand-in takes its place"
        install -m 0755 /dev/null "$STAGE/$bin"
    else
        echo "package-linux: missing $BIN_DIR/$bin (build it, or give --bin-dir)" >&2
        exit 1
    fi
done
install -m 0644 "$ROOT/LICENSE" "$STAGE/LICENSE"
install -m 0644 "$ROOT/crates/poz2-render/assets/fonts/OFL-Barlow.txt" "$STAGE/OFL-Barlow.txt"

cat > "$STAGE/$APP.desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=Platoon of Zeroes 2
GenericName=Real-time strategy game
Comment=Open-source engine compatible with Company of Heroes 2 (plays with your own Steam copy)
Exec=poz2-client --menu
Icon=$APP
Terminal=false
Categories=Game;StrategyGame;
Keywords=poz2;rts;strategy;
EOF

# A brass zero on gunmetal, with two service chevrons.
cat > "$STAGE/$APP.svg" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
  <title>Platoon of Zeroes 2</title>
  <defs>
    <linearGradient id="steel" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#2c3643"/>
      <stop offset="1" stop-color="#12161c"/>
    </linearGradient>
    <linearGradient id="brass" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#edbc57"/>
      <stop offset="1" stop-color="#9a7228"/>
    </linearGradient>
  </defs>
  <rect x="8" y="8" width="240" height="240" rx="36" fill="url(#steel)" stroke="#3a4554" stroke-width="6"/>
  <g fill="#5a6675">
    <circle cx="34" cy="34" r="6"/>
    <circle cx="222" cy="34" r="6"/>
    <circle cx="34" cy="222" r="6"/>
    <circle cx="222" cy="222" r="6"/>
  </g>
  <ellipse cx="128" cy="92" rx="40" ry="52" fill="none" stroke="url(#brass)" stroke-width="22"/>
  <g fill="none" stroke="url(#brass)" stroke-width="13">
    <path d="M70 198 L128 172 L186 198"/>
    <path d="M70 224 L128 198 L186 224"/>
  </g>
</svg>
EOF

cat > "$STAGE/install.sh" <<'EOF'
#!/usr/bin/env bash
# Install Platoon of Zeroes 2 for the current user, or update an earlier install. Needs no
# root.
#
#   ./install.sh
#
# The programs go to ~/.local/share/platoon-of-zeroes-2, with links in ~/.local/bin and an
# entry in the applications menu ($XDG_DATA_HOME replaces ~/.local/share when it is set).
# README-LINUX.txt tells how to remove it.
set -euo pipefail

case "${1:-}" in
    "") ;;
    -h|--help) sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "install.sh: unknown option $1" >&2; exit 2 ;;
esac

HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
APP=platoon-of-zeroes-2
case "${XDG_DATA_HOME:-}" in /*) DATA="$XDG_DATA_HOME" ;; *) DATA="$HOME/.local/share" ;; esac
PROGRAMS="$DATA/$APP"
BIN="$HOME/.local/bin"
DESKTOP="$DATA/applications/$APP.desktop"
ICON="$DATA/icons/hicolor/scalable/apps/$APP.svg"

for name in poz2-client poz2; do
    if [[ -e "$BIN/$name" && ! -L "$BIN/$name" ]]; then
        echo "install.sh: $BIN/$name is a program from somewhere else; move it away first" >&2
        exit 1
    fi
done
mkdir -p "$PROGRAMS" "$BIN" "$(dirname "$DESKTOP")" "$(dirname "$ICON")"
for name in poz2-client poz2; do
    install -m 0755 "$HERE/$name" "$PROGRAMS/$name.new"
    # Renamed into place: this also works while the old one runs.
    mv -f "$PROGRAMS/$name.new" "$PROGRAMS/$name"
    ln -sfn "$PROGRAMS/$name" "$BIN/$name"
done
install -m 0644 "$HERE/LICENSE" "$HERE/OFL-Barlow.txt" "$HERE/README-LINUX.txt" "$PROGRAMS/"
install -m 0644 "$HERE/$APP.svg" "$ICON"
# A desktop session often starts without ~/.local/bin in its PATH.
while IFS= read -r line; do
    case "$line" in
        Exec=*) printf 'Exec="%s" --menu\n' "$PROGRAMS/poz2-client" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < "$HERE/$APP.desktop" > "$DESKTOP"
chmod 0644 "$DESKTOP"
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q "$DATA/applications" || true
fi
echo "Platoon of Zeroes 2 is installed. Start it from the applications menu, or with:"
echo "  $BIN/poz2-client --menu"
case ":$PATH:" in *":$BIN:"*) ;; *) echo "($BIN is not in your PATH, so the bare command name will not work yet.)" ;; esac
EOF
chmod 0755 "$STAGE/install.sh"

cat > "$STAGE/README-LINUX.txt" <<EOF
Platoon of Zeroes 2 (POZ2) $VERSION for Linux
==============================================

A free, open-source engine compatible with Company of Heroes 2. It contains no file of
that game: it plays with the files of YOUR OWN Steam copy. Not affiliated with or endorsed
by Relic Entertainment or SEGA.

START
-----
1. Install Company of Heroes 2 in Steam.
2. In this folder run  ./install.sh  and start "Platoon of Zeroes 2" from the
   applications menu. Or play without installing:  ./poz2-client --menu

POZ2 looks for the game in every Steam library. When it finds none, a window asks for the
folder (Steam: right-click the game > Manage > Browse local files).

SMALLER GAME FILES
------------------
Main menu > COMPACT ASSETS copies only what POZ2 reads into a folder of about 9.5 GB, for
your own use on your own machines. On the command line:  poz2 pack-assets FOLDER

COMMUNITY MAPS
--------------
Put map archives (.sga) into ~/.config/poz2/maps. Workshop maps you subscribed to are found
on their own. Turn on "Community" in the map browser to see them. To check a map file:
poz2 map-check FILE

NEEDS
-----
64-bit Linux, a Vulkan graphics driver (Mesa or NVIDIA), and ALSA, PipeWire or PulseAudio.

TROUBLE
-------
poz2.log and crash.log are in ~/.local/share/poz2.

REMOVING IT
-----------
Delete what install.sh made:
   ~/.local/share/platoon-of-zeroes-2/
   ~/.local/share/applications/platoon-of-zeroes-2.desktop
   ~/.local/share/icons/hicolor/scalable/apps/platoon-of-zeroes-2.svg
   ~/.local/bin/poz2-client  and  ~/.local/bin/poz2
Settings, replays and maps are in ~/.config/poz2 and ~/.local/share/poz2.

SOURCE
------
Free software under the GNU GPL, version 3 (LICENSE). The source code is at
https://github.com/platoon-of-zeroes-2/poz2 under the tag v$VERSION.
The Barlow fonts in the menus are under the SIL Open Font License (OFL-Barlow.txt).
EOF

echo "== Checking the bundle"
bad=0
while IFS= read -r -d '' f; do
    rel="${f#"$STAGE"/}"
    ok=0
    for a in "${ALLOWED[@]}"; do [[ "$rel" == "$a" ]] && ok=1; done
    [[ $ok -eq 1 ]] || { echo "  NOT ALLOWED in the bundle: $rel" >&2; bad=1; }
    [[ ! "${rel,,}" =~ $FORBIDDEN_RE ]] || { echo "  GAME DATA in the bundle: $rel" >&2; bad=1; }
done < <(find "$STAGE" -mindepth 1 -print0)
for a in "${ALLOWED[@]}"; do [[ -f "$STAGE/$a" ]] || { echo "  MISSING from the bundle: $a" >&2; bad=1; }; done
if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "$STAGE/$APP.desktop" || bad=1
fi
[[ $bad -eq 0 ]] || { echo "package-linux: the check of $STAGE failed" >&2; exit 1; }
echo "  only Platoon of Zeroes 2's own files, no Company of Heroes 2 data"

if [[ $DRY_RUN -eq 1 ]]; then
    ls -l "$STAGE" | awk 'NR > 1 { printf "  %s %10d %s\n", $1, $5, $NF }'
    echo "Dry run: $STAGE is ready to look at; $NAME.tar.gz was not written."
    exit 0
fi
OUT="$OUT_DIR/$NAME.tar.gz"
# Fixed owner and order: the archive names nobody, and the same input packs the same.
MTIME="@${SOURCE_DATE_EPOCH:-$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || date +%s)}"
tar -C "$OUT_DIR" --sort=name --owner=0 --group=0 --numeric-owner --mtime="$MTIME" -cf - "$NAME" | gzip -9n > "$OUT.part"
mv -f "$OUT.part" "$OUT"
echo "== $OUT ($(du -h "$OUT" | cut -f1))"
echo "   sha256 $(sha256sum "$OUT" | cut -d' ' -f1)"
