#!/usr/bin/env bash
# Watch a Company of Heroes 2 -dev match, snap a PNG when the SCAR audit
# says the camera is ready, then turn warnings.log into retail_runtime.json
# and refresh the capture sheet. This script does not launch Steam unless
# --launch is passed, and --dry-run never launches it.
set -euo pipefail

RUNNER_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$RUNNER_DIR/../.." && pwd)"
PARSER="$RUNNER_DIR/parse_warnings_log.py"
COMPARE="$REPO_ROOT/tools/capture/compare_captures.py"
DEFAULT_ROOT="${POZ2_RESEARCH_DIR:-$HOME/data-home/ai-data}/opencoh2-captures"
APP_ID="231430"

DRY_RUN=0
WATCH=0
LAUNCH=0
FROM_START=0
FACTION=""
LOG_PATH=""
ROOT="$DEFAULT_ROOT"
POZ2_PROBE=""
STOP=0

usage() {
  cat <<EOF
Usage: run_retail_audit.sh [options]

Watch Company of Heroes 2 warnings.log for POZ2_SHOT_READY markers,
save a PNG for each one, then parse the audit JSON and refresh report.html.

Steam is not launched unless you pass --launch. --dry-run prints the plan
and exits without launching Steam, writing files, or taking screenshots.

Options:
  --dry-run           Print what would run and exit 0
  --faction NAME      soviet, german, aef, west_german, british, or all
  --watch-log         Follow warnings.log until POZ2_AUDIT_DONE
  --launch            Start Company of Heroes 2 (app $APP_ID) with -dev
  --from-start        In --watch-log, replay markers already in the log
  --log PATH          Use this warnings.log instead of searching
  --root DIR          Capture root (default: $DEFAULT_ROOT)
  --poz2 PATH     POZ2 height-probe JSON for the parser
  -h, --help          Show this help

In the match console (Steam launch option -dev):

  g_poz2_capture_root = "Z:<root>/retail"; dofile("Z:<checkout>/tools/retail-runner/scar_auto_audit.scar")

The runner prints that line with the paths filled in.
EOF
}

require_value() {
  local flag="$1"
  local value="${2-}"
  if [[ -z "$value" || "$value" == --* ]]; then
    echo "Missing a value for ${flag}." >&2
    exit 2
  fi
}

valid_faction() {
  case "$1" in
    soviet|german|aef|west_german|british|all) return 0 ;;
  esac
  return 1
}

discover_log() {
  python3 "$PARSER" --find-log
}

retail_dir() {
  printf '%s\n' "${ROOT%/}/retail"
}

write_faction_request() {
  local dest
  dest="$(retail_dir)/audit_request.lua"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    if [[ -n "$FACTION" ]]; then
      echo "Would write faction request ${FACTION} to ${dest}"
    else
      echo "Would clear any old faction request at ${dest}"
    fi
    return 0
  fi
  mkdir -p "$(retail_dir)"
  if [[ -n "$FACTION" ]]; then
    printf 'g_poz2_audit_faction_request = "%s"\n' "$FACTION" > "$dest"
  else
    printf 'g_poz2_audit_faction_request = nil\n' > "$dest"
  fi
  echo "Faction request: ${dest}"
}

launch_steam() {
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "Dry run: not launching Steam."
    return 0
  fi
  if ! command -v steam >/dev/null 2>&1; then
    echo "steam is not on PATH, so Company of Heroes 2 was not launched." >&2
    return 1
  fi
  echo "Launching Company of Heroes 2 (app ${APP_ID}) with -dev."
  steam -applaunch "$APP_ID" -dev
}

is_png() {
  local path="$1"
  local signature=""
  if [[ ! -s "$path" ]]; then
    return 1
  fi
  signature="$(dd if="$path" bs=8 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')"
  [[ "$signature" == "89504e470d0a1a0a" ]]
}

try_shot_tool() {
  local tool="$1"
  local dest="$2"
  rm -f "$dest"
  case "$tool" in
    grim)
      timeout 20 grim "$dest" >/dev/null 2>&1 || true
      ;;
    spectacle)
      timeout 20 spectacle -f -b -n -o "$dest" >/dev/null 2>&1 || true
      ;;
    gnome-screenshot)
      timeout 20 gnome-screenshot -f "$dest" >/dev/null 2>&1 || true
      ;;
    scrot)
      timeout 20 scrot "$dest" >/dev/null 2>&1 || true
      ;;
    import)
      timeout 20 import -window root "$dest" >/dev/null 2>&1 || true
      ;;
    *)
      return 1
      ;;
  esac
  local spins=0
  while [[ "$spins" -lt 8 ]]; do
    if is_png "$dest"; then
      return 0
    fi
    spins=$((spins + 1))
    sleep 0.25
  done
  rm -f "$dest"
  return 1
}

take_screenshot() {
  local dest="$1"
  local tool
  for tool in grim spectacle gnome-screenshot scrot import; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      continue
    fi
    if try_shot_tool "$tool" "$dest"; then
      printf '%s\n' "$tool"
      return 0
    fi
  done
  return 1
}

safe_shot_name() {
  local raw="$1"
  raw="${raw//$'\r'/}"
  raw="${raw%%$'\n'*}"
  if [[ ! "$raw" =~ ^[A-Za-z0-9._-]+\.png$ ]]; then
    return 1
  fi
  printf '%s\n' "$raw"
}

snap_marker() {
  local filename="$1"
  local dest ack tool
  filename="$(safe_shot_name "$filename" || true)"
  if [[ -z "$filename" ]]; then
    echo "Ignoring a shot marker that is not a plain PNG name." >&2
    return 0
  fi
  dest="$(retail_dir)/${filename}"
  ack="$(retail_dir)/shot_ack.txt"
  mkdir -p "$(retail_dir)"
  echo "Shot ready: ${filename}"
  tool=""
  set +e
  tool="$(take_screenshot "$dest")"
  local status=$?
  set -e
  # The SCAR script waits until this file names the shot it asked for.
  printf '%s\n' "$filename" > "$ack"
  if [[ "$status" -ne 0 || -z "$tool" ]]; then
    echo "Screenshot failed for ${filename}. Tried grim, spectacle, gnome-screenshot, scrot, and import." >&2
    return 0
  fi
  echo "Saved ${dest} (${tool})."
}

handle_line() {
  local line="$1"
  local marker="POZ2_SHOT_READY:"
  if [[ "$line" == *"$marker"* ]]; then
    local rest="${line#*"$marker"}"
    rest="${rest%%[^A-Za-z0-9._-]*}"
    snap_marker "$rest"
  fi
  if [[ "$line" == *"POZ2_AUDIT_DONE"* ]]; then
    echo "Audit finished in the match."
    STOP=1
  fi
}

watch_log() {
  local offset=0 size chunk start
  local buffer=""
  echo "Watching for POZ2_SHOT_READY and POZ2_AUDIT_DONE."
  echo "Ctrl+C stops the watch and still parses whatever reached the log."
  while [[ "$STOP" -eq 0 ]]; do
    if [[ -z "$LOG_PATH" || ! -f "$LOG_PATH" ]]; then
      set +e
      LOG_PATH="$(discover_log)"
      set -e
      if [[ -z "$LOG_PATH" || ! -f "$LOG_PATH" ]]; then
        LOG_PATH=""
        echo "Waiting for the Proton warnings.log."
        sleep 1
        continue
      fi
      echo "Log: ${LOG_PATH}"
      if [[ "$FROM_START" -eq 1 ]]; then
        offset=0
      else
        offset="$(stat -c %s "$LOG_PATH")"
      fi
    fi
    size="$(stat -c %s "$LOG_PATH")"
    if [[ "$size" -lt "$offset" ]]; then
      offset=0
    fi
    if [[ "$size" -gt "$offset" ]]; then
      start=$((offset + 1))
      chunk="$(tail -c +"$start" "$LOG_PATH" | head -c $((size - offset)) || true)"
      offset="$size"
      buffer+="$chunk"
      while [[ "$buffer" == *$'\n'* ]]; do
        local line="${buffer%%$'\n'*}"
        buffer="${buffer#*$'\n'}"
        handle_line "$line"
        if [[ "$STOP" -eq 1 ]]; then
          break
        fi
      done
    fi
    if [[ "$STOP" -eq 0 ]]; then
      sleep 0.25
    fi
  done
}

run_parse() {
  local -a args
  args=(python3 "$PARSER" --out "$(retail_dir)/retail_runtime.json")
  if [[ -n "$LOG_PATH" ]]; then
    args+=(--log "$LOG_PATH")
  fi
  if [[ -n "$FACTION" ]]; then
    args+=(--faction "$FACTION")
  fi
  if [[ -n "$POZ2_PROBE" ]]; then
    args+=(--poz2 "$POZ2_PROBE")
  fi
  if [[ "$DRY_RUN" -eq 1 ]]; then
    printf 'Would run:'
    printf ' %q' "${args[@]}"
    printf '\n'
    return 0
  fi
  "${args[@]}"
}

run_compare() {
  if [[ ! -f "$COMPARE" ]]; then
    echo "compare_captures.py was not found at ${COMPARE}" >&2
    return 1
  fi
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "Would run: python3 ${COMPARE}"
    return 0
  fi
  python3 "$COMPARE"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --watch-log)
      WATCH=1
      shift
      ;;
    --launch)
      LAUNCH=1
      shift
      ;;
    --from-start)
      FROM_START=1
      shift
      ;;
    --faction)
      require_value "$1" "${2-}"
      FACTION="$2"
      shift 2
      ;;
    --faction=*)
      FACTION="${1#*=}"
      shift
      ;;
    --log)
      require_value "$1" "${2-}"
      LOG_PATH="$2"
      shift 2
      ;;
    --log=*)
      LOG_PATH="${1#*=}"
      shift
      ;;
    --root)
      require_value "$1" "${2-}"
      ROOT="$2"
      shift 2
      ;;
    --root=*)
      ROOT="${1#*=}"
      shift
      ;;
    --poz2)
      require_value "$1" "${2-}"
      POZ2_PROBE="$2"
      shift 2
      ;;
    --poz2=*)
      POZ2_PROBE="${1#*=}"
      shift
      ;;
    *)
      echo "Unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -n "$FACTION" ]] && ! valid_faction "$FACTION"; then
  echo "Unknown faction '${FACTION}'. Use soviet, german, aef, west_german, british, or all." >&2
  exit 2
fi

if [[ -z "$LOG_PATH" ]]; then
  set +e
  LOG_PATH="$(discover_log)"
  discover_status=$?
  set -e
  if [[ "$discover_status" -ne 0 ]]; then
    LOG_PATH=""
  fi
fi

echo "Retail audit runner"
echo "SCAR: ${RUNNER_DIR}/scar_auto_audit.scar"
echo "Capture folder: $(retail_dir)"
if [[ -n "$LOG_PATH" ]]; then
  echo "warnings.log: ${LOG_PATH}"
else
  echo "warnings.log: not found yet"
fi
if [[ -n "$FACTION" ]]; then
  echo "Faction request: ${FACTION}"
else
  echo "Faction request: the faction you are playing"
fi
echo "Console: g_poz2_capture_root = \"Z:$(retail_dir)\"; dofile(\"Z:${RUNNER_DIR}/scar_auto_audit.scar\")"

if [[ "$DRY_RUN" -eq 1 ]]; then
  if [[ "$LAUNCH" -eq 1 ]]; then
    echo "Dry run: not launching Steam."
  else
    echo "Steam will not be launched."
  fi
  if [[ "$WATCH" -eq 1 ]]; then
    echo "Would watch the log for POZ2_SHOT_READY markers and save PNGs."
  fi
  write_faction_request
  run_parse
  run_compare
  exit 0
fi

write_faction_request

if [[ "$LAUNCH" -eq 1 ]]; then
  launch_steam
else
  echo "Steam will not be launched."
fi

trap 'STOP=1' INT TERM
if [[ "$WATCH" -eq 1 ]]; then
  watch_log
fi
trap - INT TERM

if [[ "$WATCH" -eq 1 && -z "$LOG_PATH" ]]; then
  echo "No warnings.log appeared, so there was nothing to parse." >&2
  exit 1
fi

run_parse
run_compare
