#!/usr/bin/env bash
# Publish client builds for the launch auto-updater (Milestone 67; Milestone 76 rebrand
# and Ed25519 signing).
#
#   scripts/publish-release.sh [--linux path] [--windows path] [--only linux|windows]
#                              [--key-file path] [--dry-run] [--force]
#
# Defaults:
#   --linux    target/release/poz2-client
#   --windows  /tmp/opencoh2-win-target/x86_64-pc-windows-msvc/release/poz2-client.exe
#
# Steps:
#   1. Version from Cargo.toml, short commit from git; refuses a build whose stamped
#      "<version> (<commit>)" differs from those (a mismatched manifest would make every
#      client update in a loop). --force skips that check.
#   2. SHA-256 and byte size of each binary; writes manifest.json:
#        {"version","commit","published_at","platforms":{"linux":{file,size,sha256},
#                                                         "windows":{...}}}
#      The format is unchanged since Milestone 67, so every installed client (OpenCoH2
#      bundles included) keeps updating from the same server.
#   3. Signs manifest.json with the Ed25519 release key when one is available
#      (--key-file, $POZ2_RELEASE_SIGNING_KEY_FILE, $POZ2_RELEASE_SIGNING_KEY, or
#      ~/.config/poz2/release-keys/poz2-release.key), with target/release/poz2
#      sign-release: manifest.json.sig. Clients with a release key then refuse any
#      manifest whose signature does not verify. The key is never printed.
#   4. Uploads the binaries, then the manifest (and its signature), to the release folder
#      on the game server (default /var/lib/opencoh2/releases, owner opencoh2 or poz2,
#      mode 0644). Each file is staged and renamed into place, so a client never sees half
#      a file; an old signature is removed before the new manifest goes live. Builds no
#      longer named by the new or the previous manifest are removed.
#   5. Checks the live manifest through the update service on the server (the token stays
#      on the server) and, when an update token and URL are configured here, through the
#      public URL too. The token is never printed or put on a command line.
#
# --only linux|windows publishes one platform; the manifest then names only that one.
# --dry-run builds (and signs) manifest.json locally and prints it without uploading.
#
# Environment / local config (never in git; ~/.config/poz2/<name>, else the pre-rebrand
# ~/.config/opencoh2/<name>):
#   POZ2_BUGS_SSH        SSH target of the game server (or one line in bugs-ssh), the same
#                        as scripts/poz2-bugs
#   POZ2_RELEASES_DIR    release folder on the server (default /var/lib/opencoh2/releases)
#   POZ2_UPDATE_URL      public update site (or one line in update-url); optional
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONFIG_BASE="${XDG_CONFIG_HOME:-$HOME/.config}"
config_file() {
    if [[ -e "$CONFIG_BASE/poz2/$1" ]]; then echo "$CONFIG_BASE/poz2/$1"; else echo "$CONFIG_BASE/opencoh2/$1"; fi
}
LINUX_BIN="$ROOT/target/release/poz2-client"
WINDOWS_BIN="/tmp/opencoh2-win-target/x86_64-pc-windows-msvc/release/poz2-client.exe"
POZ2_CLI="$ROOT/target/release/poz2"
ONLY=""
DRY_RUN=0
FORCE=0
KEY_FILE="${POZ2_RELEASE_SIGNING_KEY_FILE:-}"
RELEASES_DIR="${POZ2_RELEASES_DIR:-${OPENCOH2_RELEASES_DIR:-/var/lib/opencoh2/releases}}"
UPDATE_URL="${POZ2_UPDATE_URL:-${OPENCOH2_UPDATE_URL:-}}"
if [[ -z "$UPDATE_URL" && -r "$(config_file update-url)" ]]; then
    IFS= read -r UPDATE_URL < "$(config_file update-url)" || true
fi
UPDATE_URL="${UPDATE_URL%/}"

die() { printf 'publish-release: %s\n' "$*" >&2; exit 1; }
say() { printf '\n== %s\n' "$*"; }

while [[ $# -gt 0 ]]; do
    case "$1" in
        --linux) LINUX_BIN="${2:?--linux needs a path}"; shift 2 ;;
        --windows) WINDOWS_BIN="${2:?--windows needs a path}"; shift 2 ;;
        --only) ONLY="${2:?--only needs linux or windows}"; shift 2 ;;
        --key-file) KEY_FILE="${2:?--key-file needs a path}"; shift 2 ;;
        --dry-run) DRY_RUN=1; shift ;;
        --force) FORCE=1; shift ;;
        -h|--help) sed -n '2,45p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
done
case "$ONLY" in ""|linux|windows) ;; *) die "--only takes linux or windows" ;; esac

SSH_TARGET="${POZ2_BUGS_SSH:-${OPENCOH2_BUGS_SSH:-}}"
if [[ -z "$SSH_TARGET" && -r "$(config_file bugs-ssh)" ]]; then
    IFS= read -r SSH_TARGET < "$(config_file bugs-ssh)" || true
fi
[[ $DRY_RUN -eq 1 || -n "$SSH_TARGET" ]] \
    || die "no SSH target: set POZ2_BUGS_SSH or write it to $CONFIG_BASE/poz2/bugs-ssh"
[[ "$RELEASES_DIR" == /* && "$RELEASES_DIR" != *[[:space:]]* ]] || die "bad POZ2_RELEASES_DIR"

# The signing key, when there is one (never printed).
if [[ -z "$KEY_FILE" && -z "${POZ2_RELEASE_SIGNING_KEY:-}" ]]; then
    default_key="$CONFIG_BASE/poz2/release-keys/poz2-release.key"
    [[ -r "$default_key" ]] && KEY_FILE="$default_key"
fi
SIGN=0
if [[ -n "$KEY_FILE" || -n "${POZ2_RELEASE_SIGNING_KEY:-}" ]]; then
    [[ -z "$KEY_FILE" || -r "$KEY_FILE" ]] || die "cannot read the release key file $KEY_FILE"
    [[ -x "$POZ2_CLI" ]] || die "signing needs $POZ2_CLI (cargo build --release --bin poz2)"
    SIGN=1
fi

cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "no x.y.z version in Cargo.toml (got '$VERSION')"
COMMIT="$(git rev-parse --short=7 HEAD 2>/dev/null || true)"
[[ "$COMMIT" =~ ^[0-9a-f]{7}$ ]] || die "cannot read the git commit"
TREE_STAMP="$(git ls-tree --full-tree HEAD Cargo.toml crates 2>/dev/null | git hash-object --stdin 2>/dev/null | cut -c1-12 || true)"
[[ "$TREE_STAMP" =~ ^[0-9a-f]{12}$ ]] || TREE_STAMP=""
STAMP="$VERSION ($COMMIT)"

sha256_of() { sha256sum "$1" | cut -d' ' -f1; }
size_of() { stat -c %s "$1"; }

# Platform list: name, local path, published file name.
PLATFORMS=()
[[ "$ONLY" != windows ]] && PLATFORMS+=("linux|$LINUX_BIN|poz2-client-$VERSION-$COMMIT-linux")
[[ "$ONLY" != linux ]] && PLATFORMS+=("windows|$WINDOWS_BIN|poz2-client-$VERSION-$COMMIT-windows.exe")

say "Checking builds for v$STAMP"
for entry in "${PLATFORMS[@]}"; do
    IFS='|' read -r platform path _ <<< "$entry"
    [[ -f "$path" ]] || die "missing $platform build: $path (build it, or pass --$platform / --only)"
    if [[ $FORCE -eq 0 ]]; then
        if [[ "$platform" == linux ]]; then
            got="$("$path" --version 2>/dev/null || true)"
            [[ "$got" == *"$STAMP"* ]] \
                || die "$path says '$got', expected '$STAMP' (rebuild from this commit, or --force)"
        elif ! LC_ALL=C grep -aqF "$STAMP" "$path"; then
            die "$path does not carry the stamp '$STAMP' (rebuild from this commit, or --force)"
        fi
    fi
    if [[ $FORCE -eq 1 ]]; then
        echo "  $platform: $path ($(size_of "$path") bytes), stamp check skipped (--force)"
    else
        echo "  $platform: $path ($(size_of "$path") bytes) carries $STAMP"
    fi
    # Never ship a binary that still contains the builder's local home path in panic strings.
    if [[ -n "${HOME:-}" && "$HOME" != "/" && ${#HOME} -gt 3 ]]; then
        if LC_ALL=C grep -aqF "$HOME" "$path"; then
            die "$path contains local builder path — rebuild with RUSTFLAGS=\"--remap-path-prefix=\$HOME=/src\""
        fi
    fi
done

WORK="$(mktemp -d "${TMPDIR:-/tmp}/poz2-publish.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
MANIFEST="$WORK/manifest.json"
{
    printf '{\n  "version": "%s",\n  "commit": "%s",\n' "$VERSION" "$COMMIT"
    if [[ -n "$TREE_STAMP" ]]; then
        printf '  "tree_stamp": "%s",\n' "$TREE_STAMP"
    fi
    printf '  "published_at": "%s",\n  "platforms": {\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    sep=""
    for entry in "${PLATFORMS[@]}"; do
        IFS='|' read -r platform path file <<< "$entry"
        printf '%s    "%s": { "file": "%s", "size": %s, "sha256": "%s" }' \
            "$sep" "$platform" "$file" "$(size_of "$path")" "$(sha256_of "$path")"
        sep=$',\n'
    done
    printf '\n  }\n}\n'
} > "$MANIFEST"
python3 -I -c 'import json,sys; json.load(open(sys.argv[1]))' "$MANIFEST" 2>/dev/null \
    || die "generated manifest.json is not valid JSON"
say "manifest.json"
cat "$MANIFEST"

if [[ $SIGN -eq 1 ]]; then
    say "Signing manifest.json (Ed25519)"
    if [[ -n "$KEY_FILE" ]]; then
        "$POZ2_CLI" sign-release --key-file "$KEY_FILE" "$MANIFEST"
    else
        "$POZ2_CLI" sign-release "$MANIFEST"
    fi
    [[ -s "$MANIFEST.sig" ]] || die "signing produced no manifest.json.sig"
else
    say "No release signing key here: publishing an unsigned manifest"
    echo "  (create one with: poz2 keygen; see README.md, Release signing)"
fi

if [[ $DRY_RUN -eq 1 ]]; then
    say "Dry run: nothing uploaded"
    exit 0
fi

SSH=(ssh -o BatchMode=yes -o ConnectTimeout=10 "$SSH_TARGET")

say "Uploading to $RELEASES_DIR on the game server"
INCOMING="$RELEASES_DIR/.incoming-$COMMIT-$$"
# The service owner: poz2 on a new server, opencoh2 on one deployed before the rebrand.
"${SSH[@]}" "bash -s -- $(printf '%q ' "$RELEASES_DIR" "$INCOMING")" <<'REMOTE'
set -euo pipefail
owner=poz2; id -u poz2 >/dev/null 2>&1 || owner=opencoh2
install -d -m 0755 -o "$owner" -g "$owner" "$1"
install -d -m 0700 "$2"
REMOTE
for entry in "${PLATFORMS[@]}"; do
    IFS='|' read -r platform path file <<< "$entry"
    echo "  $platform -> $file"
    scp -q -o BatchMode=yes -o ConnectTimeout=10 "$path" "$SSH_TARGET:$INCOMING/$file"
done
scp -q -o BatchMode=yes -o ConnectTimeout=10 "$MANIFEST" "$SSH_TARGET:$INCOMING/manifest.json"
if [[ $SIGN -eq 1 ]]; then
    scp -q -o BatchMode=yes -o ConnectTimeout=10 "$MANIFEST.sig" "$SSH_TARGET:$INCOMING/manifest.json.sig"
fi

# On the server: check each upload's hash, move the binaries into place (install to a
# dot-name, then rename: atomic within the folder), drop the old signature, then the
# manifest, then its signature, then prune.
EXPECT=""
for entry in "${PLATFORMS[@]}"; do
    IFS='|' read -r _ path file <<< "$entry"
    EXPECT+="$(sha256_of "$path")  $file"$'\n'
done
"${SSH[@]}" "bash -s -- $(printf '%q ' "$RELEASES_DIR" "$INCOMING")" <<REMOTE
set -euo pipefail
DIR="\$1"; IN="\$2"
owner=poz2; id -u poz2 >/dev/null 2>&1 || owner=opencoh2
cd "\$IN"
printf '%s' $(printf '%q' "$EXPECT") | sha256sum -c --quiet -
for f in poz2-client-*; do
    install -m 0644 -o "\$owner" -g "\$owner" "\$f" "\$DIR/.\$f.tmp"
    mv -f "\$DIR/.\$f.tmp" "\$DIR/\$f"
done
keep_prev=""
[ -f "\$DIR/manifest.json" ] && keep_prev="\$(grep -o '"file": *"[^"]*"' "\$DIR/manifest.json" | sed 's/.*"\\([^"]*\\)"\$/\\1/' || true)"
rm -f "\$DIR/manifest.json.sig"
install -m 0644 -o "\$owner" -g "\$owner" manifest.json "\$DIR/.manifest.json.tmp"
mv -f "\$DIR/.manifest.json.tmp" "\$DIR/manifest.json"
if [ -f manifest.json.sig ]; then
    install -m 0644 -o "\$owner" -g "\$owner" manifest.json.sig "\$DIR/.manifest.json.sig.tmp"
    mv -f "\$DIR/.manifest.json.sig.tmp" "\$DIR/manifest.json.sig"
fi
keep_new="\$(grep -o '"file": *"[^"]*"' "\$DIR/manifest.json" | sed 's/.*"\\([^"]*\\)"\$/\\1/')"
for f in "\$DIR"/poz2-client-* "\$DIR"/opencoh2-client-*; do
    [ -e "\$f" ] || continue
    b="\$(basename "\$f")"
    if ! printf '%s\n%s\n' "\$keep_new" "\$keep_prev" | grep -qxF "\$b"; then
        rm -f "\$f" && echo "  pruned \$b"
    fi
done
cd /
rm -rf "\$IN"
ls -l "\$DIR"
REMOTE

say "Verifying the live manifest"
# Through the update service on the server; the token is read there and never leaves it.
LIVE="$("${SSH[@]}" 'command -v curl >/dev/null || { echo NO_CURL; exit 0; }
  t=""
  for f in /etc/poz2/update.token /etc/opencoh2/update.token; do
    [ -r "$f" ] && { t="$(tr -d "[:space:]" < "$f")"; break; }
  done
  [ -n "$t" ] || { echo NO_TOKEN; exit 0; }
  printf "X-OpenCoH2-Update-Token: %s\n" "$t" | curl -sf -m 10 -H @- http://127.0.0.1:8080/api/update/manifest || echo FETCH_FAILED')"
case "$LIVE" in
    NO_CURL) echo "  (no curl on the server; skipped the local HTTP check)" ;;
    NO_TOKEN) die "the server has no update.token; manifest uploaded but not served" ;;
    FETCH_FAILED) die "the update service did not serve the manifest (is it running with --releases-dir and --update-token-file?)" ;;
    *)
        [[ "$LIVE" == *"\"version\": \"$VERSION\""* && "$LIVE" == *"\"commit\": \"$COMMIT\""* ]] \
            || die "the server serves a different manifest: $LIVE"
        echo "  the update service on the server serves v$STAMP" ;;
esac

TOKEN_FILE="$(config_file update-token)"
if [[ -n "$UPDATE_URL" && -r "$TOKEN_FILE" ]] && command -v curl >/dev/null; then
    # The header reaches curl on stdin, never on the command line.
    if PUBLIC="$(printf 'X-OpenCoH2-Update-Token: %s\n' "$(tr -d '[:space:]' < "$TOKEN_FILE")" \
        | curl -sf -m 10 -H @- "$UPDATE_URL/api/update/manifest")"; then
        [[ "$PUBLIC" == *"\"commit\": \"$COMMIT\""* ]] || die "the public update URL serves another manifest: $PUBLIC"
        echo "  the public update URL serves v$STAMP"
    else
        die "the public update URL did not answer with the local token (proxy route?)"
    fi
else
    echo "  (no update-url and update-token here; skipped the public URL check)"
fi
say "Published Platoon of Zeroes 2 v$STAMP$([[ $SIGN -eq 1 ]] && echo ', Ed25519-signed')"
