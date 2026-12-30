#!/usr/bin/env bash
# Build the Windows release zip of Platoon of Zeroes 2, on Linux (cargo-xwin) or in Git Bash
# on Windows.
#
#   scripts/package-windows.sh [--skip-build] [--bin-dir dir] [--out-dir dir] [--dry-run]
#
# Writes dist/poz2-<version>-windows-x86_64.zip and the folder it was packed from (dist/ is
# ignored by git), holding
#   poz2-client.exe, poz2.exe         the game and its command line tools
#   Create-Desktop-Shortcut.ps1       makes desktop and Start menu shortcuts
#   poz2.iss                          Inno Setup script for a one-click installer
#   README-WINDOWS.txt, LICENSE.txt
#   OFL-Barlow.txt                    licence of the fonts inside poz2-client.exe
#
#   --skip-build   package the binaries that are already built
#   --bin-dir dir  take poz2-client.exe and poz2.exe from dir; builds nothing
#   --out-dir dir  write to dir instead of dist/
#   --dry-run      build nothing and pack nothing: only assemble the folder, check it and
#                  list it. A binary that is not built yet is an empty stand-in
#
# No Company of Heroes 2 file is ever packaged: a file that is not on the list above, or has
# a game-data extension, fails the build.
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
        -h|--help) sed -n '2,23p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "package-windows: unknown option $1" >&2; exit 2 ;;
    esac
done

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n1)"
[[ -n "$VERSION" ]] || { echo "package-windows: no version in Cargo.toml" >&2; exit 1; }
NAME="poz2-$VERSION-windows-x86_64"
ALLOWED=(poz2-client.exe poz2.exe Create-Desktop-Shortcut.ps1 poz2.iss README-WINDOWS.txt LICENSE.txt OFL-Barlow.txt)
FORBIDDEN_RE='\.(sga|rgd|sgb|rgt|rgm|rga|rgo|rec|dds|tga|wav|ogg|mp3|wem|smf|ucs|module|bnk|fda|gfx|lua|scar|bik|usm|ttf|png|jpg|dll)$'

if [[ -z "$BIN_DIR" ]]; then
    TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
    case "$(uname -s)" in
        MINGW*|MSYS*|CYGWIN*) BIN_DIR="$TARGET/release"; BUILD=(cargo build) ;;
        *) BIN_DIR="$TARGET/x86_64-pc-windows-msvc/release"; BUILD=(cargo xwin build --target x86_64-pc-windows-msvc) ;;
    esac
    if [[ $SKIP_BUILD -eq 0 && $DRY_RUN -eq 0 ]]; then
        echo "== Building Windows release binaries: ${BUILD[*]}"
        (cd "$ROOT" && "${BUILD[@]}" --release --bin poz2-client --bin poz2)
    fi
fi

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"
STAGE="$OUT_DIR/$NAME"
mkdir -p "$STAGE"
echo "== Staging $STAGE"
for bin in poz2-client.exe poz2.exe; do
    if [[ -f "$BIN_DIR/$bin" ]]; then
        cp "$BIN_DIR/$bin" "$STAGE/$bin"
        if grep -qaF "$HOME/" "$STAGE/$bin"; then
            echo "  WARNING: $bin holds paths of your home folder; do not publish it (docs/packaging.md)" >&2
        fi
    elif [[ $DRY_RUN -eq 1 ]]; then
        echo "  $bin is not built: an empty stand-in takes its place"
        : > "$STAGE/$bin"
    else
        echo "package-windows: missing $BIN_DIR/$bin (build it, or give --bin-dir)" >&2
        exit 1
    fi
done

# Notepad and old PowerShell want CRLF line ends.
crlf() { sed 's/\r$//; s/$/\r/'; }
crlf < "$ROOT/LICENSE" > "$STAGE/LICENSE.txt"
crlf < "$ROOT/crates/poz2-render/assets/fonts/OFL-Barlow.txt" > "$STAGE/OFL-Barlow.txt"
sed "s/#define AppVersion \"0\.0\.0\"/#define AppVersion \"$VERSION\"/" "$ROOT/packaging/windows/poz2.iss" | crlf > "$STAGE/poz2.iss"
grep -qF "#define AppVersion \"$VERSION\"" "$STAGE/poz2.iss" || { echo "package-windows: poz2.iss has no AppVersion line to fill" >&2; exit 1; }

crlf > "$STAGE/Create-Desktop-Shortcut.ps1" <<'EOF'
# Put Platoon of Zeroes 2 on the desktop and in the Start menu, for the current user.
#
#   powershell -ExecutionPolicy Bypass -File Create-Desktop-Shortcut.ps1
#
# The shortcuts point at the folder this script is in: run it again after moving the folder.
$ErrorActionPreference = 'Stop'
$game = Join-Path $PSScriptRoot 'poz2-client.exe'
if (-not (Test-Path -LiteralPath $game)) {
    throw 'poz2-client.exe is not beside this script. Extract the whole zip first.'
}
$shell = New-Object -ComObject WScript.Shell
foreach ($place in 'Desktop', 'Programs') {
    $folder = [Environment]::GetFolderPath($place)
    $link = $shell.CreateShortcut((Join-Path $folder 'Platoon of Zeroes 2.lnk'))
    $link.TargetPath = $game
    $link.Arguments = '--menu'
    $link.WorkingDirectory = $PSScriptRoot
    $link.IconLocation = "$game,0"
    $link.Description = 'Platoon of Zeroes 2'
    $link.Save()
    Write-Host "Created $($link.FullName)"
}
EOF

crlf > "$STAGE/README-WINDOWS.txt" <<EOF
Platoon of Zeroes 2 (POZ2) $VERSION for Windows
================================================

A free, open-source engine compatible with Company of Heroes 2. It contains no file of
that game: it plays with the files of YOUR OWN Steam copy. Not affiliated with or endorsed
by Relic Entertainment or SEGA.

START
-----
1. Install Company of Heroes 2 in Steam.
2. Right-click the zip > "Extract All..." and pick a folder you can write to, for example
   in Documents. Do not run the game from inside the zip.
3. Double-click poz2-client.exe. If SmartScreen says "Windows protected your PC", choose
   "More info" > "Run anyway": the program is not code-signed.

For shortcuts on the desktop and in the Start menu, right-click
Create-Desktop-Shortcut.ps1 > "Run with PowerShell". If Windows refuses, open a terminal in
this folder and run
   powershell -ExecutionPolicy Bypass -File Create-Desktop-Shortcut.ps1

POZ2 looks for the game in every Steam library. When it finds none, a window asks for the
folder (Steam: right-click the game > Manage > Browse local files).

SMALLER GAME FILES
------------------
Main menu > COMPACT ASSETS copies only what POZ2 reads into a folder of about 9.5 GB, for
your own use on your own machines. On the command line:  poz2 pack-assets FOLDER

COMMUNITY MAPS
--------------
Put map archives (.sga) into %APPDATA%\\poz2\\maps. Workshop maps you subscribed to are found
on their own. Turn on "Community" in the map browser to see them. To check a map file:
poz2 map-check FILE

NEEDS
-----
64-bit Windows 10 or 11 with a DirectX 12 or Vulkan graphics driver.

TROUBLE
-------
Press Win+R, type  %APPDATA%\\poz2  and press Enter: poz2.log and crash.log are there.

REMOVING IT
-----------
Delete this folder and the two "Platoon of Zeroes 2" shortcuts. Settings, replays and maps
are in %APPDATA%\\poz2.

SOURCE
------
Free software under the GNU GPL, version 3 (LICENSE.txt). The source code is at
https://github.com/platoon-of-zeroes-2/poz2 under the tag v$VERSION.
The Barlow fonts in the menus are under the SIL Open Font License (OFL-Barlow.txt).
poz2.iss builds an installer from this folder with Inno Setup:  iscc poz2.iss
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
[[ $bad -eq 0 ]] || { echo "package-windows: the check of $STAGE failed" >&2; exit 1; }
echo "  only Platoon of Zeroes 2's own files, no Company of Heroes 2 data"

if [[ $DRY_RUN -eq 1 ]]; then
    ls -l "$STAGE" | awk 'NR > 1 { printf "  %s %10d %s\n", $1, $5, $NF }'
    echo "Dry run: $STAGE is ready to look at; $NAME.zip was not written."
    exit 0
fi
OUT="$OUT_DIR/$NAME.zip"
if command -v zip >/dev/null 2>&1; then
    # -FS brings an older zip of this name up to date, -X leaves the builder's user id out.
    (cd "$OUT_DIR" && zip -qr -X -FS "$OUT" "$NAME")
else
    (cd "$OUT_DIR" && "$(command -v python3 || command -v python)" -m zipfile -c "$OUT" "$NAME")
fi
echo "== $OUT ($(du -h "$OUT" | cut -f1))"
echo "   sha256 $(sha256sum "$OUT" | cut -d' ' -f1)"
