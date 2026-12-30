#!/usr/bin/env bash
# Build double-click-ready Platoon of Zeroes 2 bundles for friends (Milestone 54;
# rebranded in Milestone 76).
#
#   scripts/package-friends.sh [--server host:port] [--skip-build] [--linux-only | --windows-only]
#                              [--windows-exe path/to/poz2-client.exe] [--linux-bin-dir dir]
#                              [--update-url https://host] [--update-token-file path] [--no-update]
#                              [--release-dir dir]
#
# Produces, under dist/ (ignored by git), named with the workspace version (Cargo.toml,
# 0.<milestone>.<patch>):
#   dist/PlatoonOfZeroes2-Linux-x64-v0.76.0.tar.gz   poz2-client, poz2-server, Play-PlatoonOfZeroes2.sh,
#                                                    PlatoonOfZeroes2.desktop, Install-Menu-Shortcut.sh,
#                                                    server.example.json, README-FIRST.txt
#   dist/PlatoonOfZeroes2-Windows-x64-v0.76.0.zip    poz2-client.exe, poz2-server.exe (when built),
#                                                    Play-PlatoonOfZeroes2.bat, server.example.json,
#                                                    README-FIRST.txt (only when a Windows binary exists
#                                                    or can be built here)
# The folder inside each archive keeps its plain name (PlatoonOfZeroes2-Linux-x64/), so a newer
# bundle unpacks over an older one. Friends who installed a pre-rebrand OpenCoH2 bundle keep
# it: the auto-updater swaps the new build in under the old file name, and the game reads
# their old opencoh2 settings folder.
#
# --server host:port also writes server.json into each bundle (pre-fills the friend's
# server address and opens the main menu). The address only ever lands in dist/,
# never in git.
#
# update.json (auto-update on launch, Milestone 67). With --update-token-file, or by
# default when --server is given and ~/.config/poz2/update-token (or the pre-rebrand
# ~/.config/opencoh2/update-token) exists, each bundle also gets update.json
# ({"url": ..., "token": ...}) so the game updates itself from --update-url (default:
# $POZ2_UPDATE_URL, else the one line of ~/.config/poz2/update-url). The token is never
# printed and, like the server address, only ever lands in dist/. --no-update leaves
# update.json out. Without update.json a bundle built with a release key updates from
# GitHub Releases, verifying Ed25519 signatures (Milestone 76).
#
# --release-dir dir adds that folder's manifest.json and manifest.json.sig (the signed
# release manifest) to each bundle, so a player hosting a LAN lobby can offer this exact
# signed release to friends on older builds. --linux-bin-dir dir takes poz2-client and
# poz2-server from dir instead of target/release (CI).
#
# No Company of Heroes 2 file is ever packaged: each bundle may hold only the files
# listed above, and any game-data extension (.sga, .rgd, .module, ...) fails the build.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
SERVER=""
SKIP_BUILD=0
DO_LINUX=1
DO_WINDOWS=1
WINDOWS_EXE=""
LINUX_BIN_DIR=""
RELEASE_DIR=""
UPDATE_URL=""
UPDATE_TOKEN_FILE=""
NO_UPDATE=0
# Local, never-committed settings: ~/.config/poz2/<name>, else the pre-rebrand
# ~/.config/opencoh2/<name>.
CONFIG_BASE="${XDG_CONFIG_HOME:-$HOME/.config}"
config_file() {
    local name="$1"
    if [[ -e "$CONFIG_BASE/poz2/$name" ]]; then
        echo "$CONFIG_BASE/poz2/$name"
    else
        echo "$CONFIG_BASE/opencoh2/$name"
    fi
}
DEFAULT_UPDATE_URL="${POZ2_UPDATE_URL:-${OPENCOH2_UPDATE_URL:-}}"
if [[ -z "$DEFAULT_UPDATE_URL" && -r "$(config_file update-url)" ]]; then
    IFS= read -r DEFAULT_UPDATE_URL < "$(config_file update-url)" || true
fi
DEFAULT_UPDATE_TOKEN_FILE="$(config_file update-token)"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --server) SERVER="${2:?--server needs host:port}"; shift 2 ;;
        --server=*) SERVER="${1#--server=}"; shift ;;
        --skip-build) SKIP_BUILD=1; shift ;;
        --linux-only) DO_WINDOWS=0; shift ;;
        --windows-only) DO_LINUX=0; shift ;;
        --windows-exe) WINDOWS_EXE="${2:?--windows-exe needs a path}"; shift 2 ;;
        --linux-bin-dir) LINUX_BIN_DIR="${2:?--linux-bin-dir needs a folder}"; shift 2 ;;
        --release-dir) RELEASE_DIR="${2:?--release-dir needs a folder}"; shift 2 ;;
        --update-url) UPDATE_URL="${2:?--update-url needs a URL}"; shift 2 ;;
        --update-url=*) UPDATE_URL="${1#--update-url=}"; shift ;;
        --update-token-file) UPDATE_TOKEN_FILE="${2:?--update-token-file needs a path}"; shift 2 ;;
        --update-token-file=*) UPDATE_TOKEN_FILE="${1#--update-token-file=}"; shift ;;
        --no-update) NO_UPDATE=1; shift ;;
        -h|--help) sed -n '2,45p' "${BASH_SOURCE[0]}"; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
SERVER="${SERVER:-${FRIEND_SERVER:-}}"

# update.json: explicit token file, or the default one when packaging for a server.
if [[ $NO_UPDATE -eq 1 ]]; then
    UPDATE_TOKEN_FILE=""
elif [[ -z "$UPDATE_TOKEN_FILE" && -n "$SERVER" && -r "$DEFAULT_UPDATE_TOKEN_FILE" ]]; then
    UPDATE_TOKEN_FILE="$DEFAULT_UPDATE_TOKEN_FILE"
fi
UPDATE_URL="${UPDATE_URL:-$DEFAULT_UPDATE_URL}"
UPDATE_URL="${UPDATE_URL%/}"
if [[ -n "$RELEASE_DIR" ]]; then
    [[ -f "$RELEASE_DIR/manifest.json" ]] || { echo "no manifest.json in --release-dir $RELEASE_DIR" >&2; exit 1; }
fi
if [[ -n "$UPDATE_TOKEN_FILE" ]]; then
    [[ -r "$UPDATE_TOKEN_FILE" ]] || { echo "cannot read update token file $UPDATE_TOKEN_FILE" >&2; exit 1; }
    [[ -n "$UPDATE_URL" ]] \
        || { echo "no update URL: pass --update-url, set POZ2_UPDATE_URL or write it to $CONFIG_BASE/poz2/update-url" >&2; exit 1; }
    [[ "$UPDATE_URL" =~ ^https://[A-Za-z0-9.-]+(:[0-9]+)?$ ]] \
        || { echo "--update-url must be https://host[:port] (got $UPDATE_URL)" >&2; exit 1; }
    # Validate without ever printing the token: printable, JSON-safe characters only.
    if ! tr -d '[:space:]' < "$UPDATE_TOKEN_FILE" | grep -Eqx '[A-Za-z0-9._~+/=-]{16,512}'; then
        echo "update token in $UPDATE_TOKEN_FILE must be 16-512 characters of [A-Za-z0-9._~+/=-]" >&2
        exit 1
    fi
fi

cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
[[ -n "$VERSION" ]] || { echo "no version = \"...\" line in Cargo.toml" >&2; exit 1; }
COMMIT="$(git rev-parse --short=7 HEAD 2>/dev/null || echo unknown)"
if [[ -n "$(git status --porcelain --untracked-files=no 2>/dev/null || true)" ]]; then
    COMMIT="$COMMIT+local-changes"
fi
BUILT="$(date -u +%Y-%m-%d)"
case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*|Windows_NT) HOST_OS=windows ;;
    *) HOST_OS=unix ;;
esac

say() { printf '\n== %s\n' "$*"; }

# Files a bundle may contain (anything else fails the build).
LINUX_ALLOWED=(poz2-client poz2-server Play-PlatoonOfZeroes2.sh PlatoonOfZeroes2.desktop Install-Menu-Shortcut.sh server.example.json server.json update.json manifest.json manifest.json.sig README-FIRST.txt OFL-Barlow.txt)
WINDOWS_ALLOWED=(poz2-client.exe poz2-server.exe Play-PlatoonOfZeroes2.bat server.example.json server.json update.json manifest.json manifest.json.sig README-FIRST.txt OFL-Barlow.txt)
# Company of Heroes 2 / Relic data that must never ship.
FORBIDDEN_RE='\.(sga|rgd|sgb|rgt|rgm|rga|rgo|rec|dds|tga|wav|ogg|mp3|wem|smf|ucs|module|bnk|fda|gfx|lua|scar|bik|ttf|png|jpg|dll)$'

check_bundle() {
    local dir="$1"; shift
    local allowed=("$@")
    local bad=0
    while IFS= read -r -d '' f; do
        local rel="${f#"$dir"/}"
        local ok=0
        for a in "${allowed[@]}"; do [[ "$rel" == "$a" ]] && ok=1; done
        if [[ $ok -eq 0 ]]; then
            echo "  NOT ALLOWED in bundle: $rel" >&2; bad=1
        fi
        if [[ "${rel,,}" =~ $FORBIDDEN_RE ]] || [[ "${rel,,}" == *reliccoh2* ]] || [[ "${rel,,}" == *attribarchive* ]]; then
            echo "  GAME DATA in bundle: $rel" >&2; bad=1
        fi
    done < <(find "$dir" -mindepth 1 \( -type f -o -type l \) -print0)
    if find "$dir" -mindepth 1 -type d | grep -q .; then
        echo "  subfolders are not allowed in $dir" >&2; bad=1
    fi
    [[ $bad -eq 0 ]] || { echo "bundle check failed for $dir" >&2; exit 1; }
    echo "  bundle check passed: only Platoon of Zeroes 2's own files, no Company of Heroes 2 data"
}

write_server_files() {
    local dir="$1"
    cp "$ROOT/server.example.json" "$dir/server.example.json"
    # The licence of the fonts inside the client goes wherever the client goes.
    cp "$ROOT/crates/poz2-render/assets/fonts/OFL-Barlow.txt" "$dir/OFL-Barlow.txt"
    if [[ -n "$RELEASE_DIR" ]]; then
        cp "$RELEASE_DIR/manifest.json" "$dir/manifest.json"
        [[ -f "$RELEASE_DIR/manifest.json.sig" ]] && cp "$RELEASE_DIR/manifest.json.sig" "$dir/manifest.json.sig"
        echo "  release manifest added (lets this player offer the signed release when hosting)"
    fi
    if [[ -n "$SERVER" ]]; then
        printf '{\n  "server": "%s",\n  "open_menu": true\n}\n' "$SERVER" > "$dir/server.json"
        echo "  server.json written for $SERVER"
    fi
    if [[ -n "$UPDATE_TOKEN_FILE" ]]; then
        # The token goes straight from its file into update.json; it is never echoed.
        local token
        token="$(tr -d '[:space:]' < "$UPDATE_TOKEN_FILE")"
        (umask 077; printf '{\n  "url": "%s",\n  "token": "%s"\n}\n' "$UPDATE_URL" "$token" > "$dir/update.json")
        chmod 0644 "$dir/update.json"
        unset token
        echo "  update.json written (auto-update from $UPDATE_URL; token not shown)"
    fi
}

update_line() {
    if [[ -n "$UPDATE_TOKEN_FILE" ]]; then
        echo
        echo "UPDATES"
        echo "-------"
        echo "This copy updates itself: when a newer Platoon of Zeroes 2 is published, the game"
        echo "downloads it at start-up (a progress bar shows; \"Skip\" plays the old one)"
        echo "and restarts. Keep update.json next to the game; do not share it."
    fi
}

server_line() {
    if [[ -n "$SERVER" ]]; then
        echo "This copy is already set up for your group's server, so the main menu's"
        echo "\"Connect to Server\" button joins it in one click."
    else
        echo "To join your group's server: rename server.example.json to server.json and"
        echo "put the server address you were given in it (\"server\": \"host:port\")."
        echo "Or type the address under Ranked Draft & Server in the main menu."
    fi
}

# ---------------------------------------------------------------------------
# Linux
# ---------------------------------------------------------------------------
build_linux() {
    local bin="${LINUX_BIN_DIR:-$ROOT/target/release}"
    if [[ $SKIP_BUILD -eq 0 && -z "$LINUX_BIN_DIR" ]]; then
        say "Building Linux release binaries"
        cargo build --release --bin poz2-client --bin poz2-server
    fi
    [[ -x "$bin/poz2-client" ]] || { echo "missing $bin/poz2-client (build first)" >&2; exit 1; }

    say "Staging PlatoonOfZeroes2-Linux-x64"
    local name=PlatoonOfZeroes2-Linux-x64
    local archive="$DIST/$name-v$VERSION.tar.gz"
    local stage="$DIST/$name"
    rm -rf "$stage" "$archive"
    mkdir -p "$stage"
    install -m 0755 "$bin/poz2-client" "$stage/poz2-client"
    [[ -x "$bin/poz2-server" ]] && install -m 0755 "$bin/poz2-server" "$stage/poz2-server"
    strip "$stage/poz2-client" 2>/dev/null || true
    [[ -f "$stage/poz2-server" ]] && { strip "$stage/poz2-server" 2>/dev/null || true; }
    write_server_files "$stage"

    cat > "$stage/Play-PlatoonOfZeroes2.sh" <<'EOF'
#!/usr/bin/env bash
# Starts Platoon of Zeroes 2 in the main menu. Double-click it (choose "Run" if asked) or run it
# from a terminal. The game writes poz2.log and crash.log to
# ~/.local/share/poz2/ (or $XDG_DATA_HOME/poz2).
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
case "${XDG_DATA_HOME:-}" in /*) DATA="$XDG_DATA_HOME/poz2" ;; *) DATA="$HOME/.local/share/poz2" ;; esac
mkdir -p "$DATA"
cd "$HERE" || exit 1
chmod +x "$HERE/poz2-client" 2>/dev/null
if [ -t 1 ]; then
    exec "$HERE/poz2-client" --menu "$@"
else
    exec "$HERE/poz2-client" --menu "$@" >"$DATA/launcher-output.log" 2>&1
fi
EOF
    chmod 0755 "$stage/Play-PlatoonOfZeroes2.sh"

    cat > "$stage/PlatoonOfZeroes2.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Platoon of Zeroes 2
Comment=Open-source engine compatible with Company of Heroes 2 (uses your own Steam copy of the game)
Exec=sh -c 'cd "$(dirname "$1")" && exec ./Play-PlatoonOfZeroes2.sh' sh %k
Icon=applications-games
Terminal=false
Categories=Game;StrategyGame;
EOF
    chmod 0755 "$stage/PlatoonOfZeroes2.desktop"

    cat > "$stage/Install-Menu-Shortcut.sh" <<'EOF'
#!/usr/bin/env bash
# Optional: adds Platoon of Zeroes 2 to your applications menu, pointing at this folder.
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$APPS"
cat > "$APPS/poz2.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Platoon of Zeroes 2
Comment=Open-source engine compatible with Company of Heroes 2 (uses your own Steam copy of the game)
Exec="$HERE/Play-PlatoonOfZeroes2.sh"
Path=$HERE
Icon=applications-games
Terminal=false
Categories=Game;StrategyGame;
DESKTOP
chmod +x "$APPS/poz2.desktop"
echo "Added Platoon of Zeroes 2 to your applications menu ($APPS/poz2.desktop)."
EOF
    chmod 0755 "$stage/Install-Menu-Shortcut.sh"

    cat > "$stage/README-FIRST.txt" <<EOF
Platoon of Zeroes 2 (POZ2) v$VERSION ($COMMIT, built $BUILT) - for Linux
=========================================================================

Clean-room open-source engine compatible with Company of Heroes 2; contains zero
copyrighted game assets; requires a legally owned Steam copy; not affiliated with or
endorsed by Relic Entertainment or SEGA.

The game shows the same version in its window title and in the bottom-right corner of
the main menu. Everyone in a multiplayer match must run the same version: the lobby
warns in red when someone does not.

Platoon of Zeroes 2 is a free, open-source engine for Company of Heroes 2. It contains
no game files: it plays with the files of YOUR OWN Steam copy of Company of Heroes 2.

THREE STEPS
-----------
1. Install Company of Heroes 2 in Steam (if it is not installed already).
2. Unpack this folder anywhere, for example in your home folder.
3. Double-click Play-PlatoonOfZeroes2.sh (pick "Run" or "Execute" if your file manager
   asks). From a terminal:  ./Play-PlatoonOfZeroes2.sh

POZ2 finds your Steam copy on its own (normal Steam, Flatpak Steam, Snap
Steam and extra Steam libraries such as /mnt/games/SteamLibrary). If it cannot,
a "Locate Company of Heroes 2" window opens: click one of the Steam libraries
it lists, press Browse..., or paste the path of your "Company of Heroes 2"
folder (Steam > right-click the game > Manage > Browse local files). It is
remembered for next time.

PLAYING WITH FRIENDS
--------------------
$(server_line)$(printf '\n'; update_line)

NEEDS
-----
A 64-bit Linux with Vulkan graphics drivers (Mesa or NVIDIA) and sound (ALSA,
PipeWire or PulseAudio). Optional: Install-Menu-Shortcut.sh adds the game to
your applications menu.

IF SOMETHING GOES WRONG
-----------------------
Logs are in ~/.local/share/poz2/ : poz2.log (every start) and
crash.log (crashes). Send those two files to whoever gave you this copy.
Your settings, profiles and replays live in the same folder.
EOF

    check_bundle "$stage" "${LINUX_ALLOWED[@]}"
    say "Packing $(basename "$archive")"
    tar -C "$DIST" -czf "$archive" "$name"
    echo "  $archive ($(du -h "$archive" | cut -f1))"
}

# ---------------------------------------------------------------------------
# Windows
# ---------------------------------------------------------------------------
find_windows_exe() {
    local name="$1"
    if [[ -n "$WINDOWS_EXE" && "$name" == poz2-client.exe ]]; then
        echo "$WINDOWS_EXE"; return 0
    fi
    if [[ -n "$WINDOWS_EXE" ]]; then
        local sibling; sibling="$(dirname "$WINDOWS_EXE")/$name"
        [[ -f "$sibling" ]] && { echo "$sibling"; return 0; }
    fi
    local candidates=()
    [[ "$HOST_OS" == windows ]] && candidates+=("$ROOT/target/release/$name")
    candidates+=("$ROOT/target/x86_64-pc-windows-msvc/release/$name" "$ROOT/target/x86_64-pc-windows-gnu/release/$name")
    for c in "${candidates[@]}"; do
        [[ -f "$c" ]] && { echo "$c"; return 0; }
    done
    return 1
}

try_build_windows() {
    [[ $SKIP_BUILD -eq 1 ]] && return 0
    if [[ "$HOST_OS" == windows ]]; then
        say "Building Windows release binaries (native)"
        cargo build --release --bin poz2-client --bin poz2-server
    elif command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 \
        && rustup target list --installed 2>/dev/null | grep -qx x86_64-pc-windows-gnu; then
        say "Cross-compiling Windows binaries (x86_64-pc-windows-gnu, MinGW)"
        cargo build --release --target x86_64-pc-windows-gnu --bin poz2-client --bin poz2-server
    elif command -v cargo-xwin >/dev/null 2>&1; then
        say "Cross-compiling Windows binaries (x86_64-pc-windows-msvc, cargo-xwin)"
        cargo xwin build --release --target x86_64-pc-windows-msvc --bin poz2-client --bin poz2-server
    else
        say "Skipping the Windows build: no Windows linker here"
        echo "  Needs one of: MinGW-w64 (x86_64-w64-mingw32-gcc) + 'rustup target add x86_64-pc-windows-gnu',"
        echo "  or cargo-xwin. Or run the 'Release' GitHub Actions workflow"
        echo "  (.github/workflows/release.yml), which builds the Windows binaries on Windows."
    fi
}

zip_dir() {
    local parent="$1" name="$2" out="$3"
    rm -f "$out"
    if command -v zip >/dev/null 2>&1; then
        (cd "$parent" && zip -qr -X "$out" "$name")
    elif command -v powershell.exe >/dev/null 2>&1; then
        (cd "$parent" && powershell.exe -NoProfile -Command "Compress-Archive -Path '$name' -DestinationPath '$(basename "$out")' -Force")
        [[ "$(cd "$parent" && pwd)/$(basename "$out")" == "$out" ]] || mv "$parent/$(basename "$out")" "$out"
    else
        local py; py="$(command -v python3 || command -v python)"
        (cd "$parent" && "$py" -m zipfile -c "$out" "$name")
    fi
}

build_windows() {
    try_build_windows
    local client server
    if ! client="$(find_windows_exe poz2-client.exe)"; then
        echo "  No poz2-client.exe available; Windows bundle not built."
        return 0
    fi
    server="$(find_windows_exe poz2-server.exe || true)"

    say "Staging PlatoonOfZeroes2-Windows-x64"
    local name=PlatoonOfZeroes2-Windows-x64
    local archive="$DIST/$name-v$VERSION.zip"
    local stage="$DIST/$name"
    rm -rf "$stage" "$archive"
    mkdir -p "$stage"
    cp "$client" "$stage/poz2-client.exe"
    [[ -n "$server" ]] && cp "$server" "$stage/poz2-server.exe"
    write_server_files "$stage"

    printf '@echo off\r\nrem Starts Platoon of Zeroes 2 in the main menu. Logs: %%APPDATA%%\\poz2\\poz2.log\r\nstart "" "%%~dp0poz2-client.exe" --menu %%*\r\n' > "$stage/Play-PlatoonOfZeroes2.bat"

    {
        cat <<EOF
Platoon of Zeroes 2 (POZ2) v$VERSION ($COMMIT, built $BUILT) - for Windows
===========================================================================

Clean-room open-source engine compatible with Company of Heroes 2; contains zero
copyrighted game assets; requires a legally owned Steam copy; not affiliated with or
endorsed by Relic Entertainment or SEGA.

The game shows the same version in its window title and in the bottom-right corner of
the main menu. Everyone in a multiplayer match must run the same version: the lobby
warns in red when someone does not.

Platoon of Zeroes 2 is a free, open-source engine for Company of Heroes 2. It contains
no game files: it plays with the files of YOUR OWN Steam copy of Company of Heroes 2.

THREE STEPS
-----------
1. Install Company of Heroes 2 in Steam (if it is not installed already).
2. Right-click this .zip > "Extract All..." and extract it anywhere, for example
   your Desktop. (Do not run it from inside the zip.)
3. Double-click poz2-client.exe (or Play-PlatoonOfZeroes2.bat).
   If Windows SmartScreen says "Windows protected your PC", click
   "More info" > "Run anyway" (the program is new and not code-signed).

POZ2 finds your Steam copy on its own (the Steam registry entries, Program
Files and Steam libraries on every drive, such as D:\\SteamLibrary). If it cannot,
a "Locate Company of Heroes 2" window opens: click one of the Steam libraries it
lists, press Browse..., or paste the path of your "Company of Heroes 2" folder
(Steam > right-click the game > Manage > Browse local files, then copy the path
from the Explorer address bar). It is remembered for next time.

PLAYING WITH FRIENDS
--------------------
EOF
        server_line
        update_line
        cat <<'EOF'

If Windows Firewall asks about poz2-client.exe, allow it on Private networks
(needed only if you host a game yourself).

NEEDS
-----
64-bit Windows 10 or 11 with DirectX 12 or Vulkan graphics drivers.

IF SOMETHING GOES WRONG
-----------------------
Press Win+R, type %APPDATA%\poz2 and press Enter. Send poz2.log (every
start) and crash.log (crashes) to whoever gave you this copy. Your settings,
profiles and replays live in the same folder.
EOF
    } | sed 's/$/\r/' > "$stage/README-FIRST.txt"

    check_bundle "$stage" "${WINDOWS_ALLOWED[@]}"
    say "Packing $(basename "$archive")"
    zip_dir "$DIST" "$name" "$archive"
    echo "  $archive ($(du -h "$archive" | cut -f1))"
}

mkdir -p "$DIST"
[[ $DO_LINUX -eq 1 && "$HOST_OS" == unix ]] && build_linux
[[ $DO_WINDOWS -eq 1 ]] && build_windows
say "Done. Bundles in $DIST:"
ls -1 "$DIST"/*.tar.gz "$DIST"/*.zip 2>/dev/null || true
