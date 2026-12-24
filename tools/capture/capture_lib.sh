# Shared walk for capture_retail.sh and capture_poz2.sh.
# Sourced, not executed. Screenshots go outside the git repo.

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  echo "Source this from capture_retail.sh or capture_poz2.sh." >&2
  exit 1
fi

: "${CAPTURE_DIR:=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}"

capture_usage() {
  local source_name="$1"
  cat <<EOF
Usage: capture_${source_name}.sh [options]

Walk shots_manifest.json and save each PNG under the capture root.
Existing files are kept unless --overwrite is set. The game is not launched
and no clicks are sent to it.

Options:
  --list                 Print the shooting order and exit
  --overwrite            Replace PNGs that are already on disk
  --countdown SECONDS    Capture when the timer ends (1 or more)
  --hotkey CHAR          Capture when this key is pressed in the terminal
                         (enter, space, or one character). With --countdown,
                         the key captures early.
  --only LIST            Comma-separated ids or filenames (01,09 or 11_t70_card.png)
  --start-at ID          Skip shots until this id or filename
  --root DIR             Capture root (default: manifest capture_root)
  --title TEXT           Window-title substring. Empty matches nothing
  --fullscreen           Ignore window geometry and grab the whole screen
  --manifest PATH        Use another shots_manifest.json
  -h, --help             Show this help

Interactive keys: Enter captures, s skips, q quits.
Countdown keys:   Enter or the hotkey captures now, s skips, q quits.

On a KDE Wayland session the reliable path is --countdown 4 with the game
focused and covering the screen. grim can grab a Hyprland window by geometry
without raising it.
EOF
}

capture_require_value() {
  local flag="$1"
  local value="${2-}"
  if [[ -z "$value" || "$value" == --* ]]; then
    echo "Missing a value for ${flag}." >&2
    exit 2
  fi
}

capture_need_python() {
  if ! command -v python3 >/dev/null 2>&1; then
    echo "python3 is required to read the manifest and write metadata.json." >&2
    exit 1
  fi
}

capture_manifest_root() {
  local manifest="$1"
  python3 - "$manifest" <<'PY'
import json
import sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
import os
research = os.environ.get("POZ2_RESEARCH_DIR") or os.path.expanduser("~/data-home/ai-data")
root = data.get("capture_root") or os.path.join(research, "opencoh2-captures")
print(os.path.expanduser(root))
PY
}

capture_shot_lines() {
  local manifest="$1"
  local only="$2"
  local start_at="$3"
  python3 - "$manifest" "$only" "$start_at" <<'PY'
import json
import sys

manifest, only, start_at = sys.argv[1:]
data = json.load(open(manifest, encoding="utf-8"))
shots = list(data["shots"])
shots.sort(key=lambda shot: (shot.get("capture_order", 1000), shot["id"]))
wanted = set()
for part in only.split(","):
    part = part.strip()
    if part:
        wanted.add(part)
started = start_at == ""
seen = False
for shot in shots:
    if not started:
        if shot["id"] == start_at or shot["filename"] == start_at:
            started = True
        else:
            continue
    seen = True
    if wanted and shot["id"] not in wanted and shot["filename"] not in wanted:
        continue
    print("%s\t%s" % (shot["id"], shot["filename"]))
if start_at and not seen:
    sys.stderr.write("No shot with id or filename %s.\n" % start_at)
    sys.exit(2)
PY
}

capture_print_card() {
  local manifest="$1"
  local shot_id="$2"
  local hint_field="$3"
  local index="$4"
  local total="$5"
  python3 - "$manifest" "$shot_id" "$hint_field" "$index" "$total" <<'PY'
import json
import sys

manifest, shot_id, hint_field, index, total = sys.argv[1:]
data = json.load(open(manifest, encoding="utf-8"))
shot = None
for item in data["shots"]:
    if item["id"] == shot_id:
        shot = item
        break
if shot is None:
    sys.stderr.write("Missing shot %s in the manifest.\n" % shot_id)
    sys.exit(2)
print("[%s/%s] %s" % (index, total, shot["filename"]))
print(shot["title"])
print()
print(shot["description"])
print()
print("Check: " + " | ".join(shot["features"]))
print("Camera: " + shot["camera"])
print("Selection: " + shot["selection"])
hint = shot.get(hint_field, "")
if isinstance(hint, str) and hint.strip():
    print()
    print(hint)
PY
}

capture_list_shots() {
  local manifest="$1"
  python3 - "$manifest" <<'PY'
import json
import sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
shots = list(data["shots"])
shots.sort(key=lambda shot: (shot.get("capture_order", 1000), shot["id"]))
print("Shooting order (gallery order is 01 through 15):")
for index, shot in enumerate(shots, start=1):
    print("%2d  %s  %-32s  %s" % (index, shot["id"], shot["filename"], shot["title"]))
PY
}

# Print "x,y wxh" and an X11 window id if one was found. Empty lines when not.
capture_resolve_window() {
  local title="$1"
  local fullscreen="$2"
  if [[ "$fullscreen" -eq 1 || -z "$title" ]]; then
    printf '\t\n'
    return 0
  fi
  python3 - "$title" <<'PY'
import shutil
import subprocess
import sys

title = sys.argv[1].lower()
skip_classes = {
    "kitty",
    "konsole",
    "alacritty",
    "org.wezfurlong.wezterm",
    "wezterm",
    "gnome-terminal",
    "xfce4-terminal",
    "yakuake",
    "code",
    "cursor",
    "gnome-console",
    "kgx",
}
skip_title_bits = ("konsole", "terminal", "capture_poz2", "capture_retail", "bash", "python")
best = None

def rejected(name, cls=""):
    lowered = name.lower()
    if cls.lower() in skip_classes:
        return True
    if "capture_poz2" in lowered or "capture_retail" in lowered:
        return True
    # A terminal whose title is the repo path contains "poz2" and a slash.
    # The game window title does not.
    if title == "poz2" and ("/" in name or lowered.endswith(".sh")):
        return True
    for bit in skip_title_bits:
        if bit in lowered:
            return True
    return False

def consider(area, geom, wid, name, cls=""):
    global best
    if area < 800 * 600 or rejected(name, cls):
        return
    if best is None or area > best[0]:
        best = (area, geom, wid, name)

def run(argv):
    try:
        return subprocess.run(
            argv,
            check=False,
            capture_output=True,
            text=True,
            timeout=2,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None

if shutil.which("hyprctl"):
    result = run(["hyprctl", "clients", "-j"])
    if result and result.returncode == 0 and result.stdout.strip().startswith("["):
        import json
        try:
            clients = json.loads(result.stdout)
        except json.JSONDecodeError:
            clients = []
        for client in clients:
            name = str(client.get("title") or "")
            if title not in name.lower():
                continue
            cls = str(client.get("class") or "").lower()
            if cls in skip_classes:
                continue
            at = client.get("at") or [0, 0]
            size = client.get("size") or [0, 0]
            if len(at) < 2 or len(size) < 2:
                continue
            width = int(size[0])
            height = int(size[1])
            geom = "%d,%d %dx%d" % (int(at[0]), int(at[1]), width, height)
            consider(width * height, geom, "", name, cls)

if best is None and shutil.which("xdotool"):
    result = run(["xdotool", "search", "--name", title])
    if result and result.returncode == 0:
        for wid in result.stdout.split():
            geo = run(["xdotool", "getwindowgeometry", "--shell", wid])
            if not geo or geo.returncode != 0:
                continue
            fields = {}
            for line in geo.stdout.splitlines():
                if "=" in line:
                    key, value = line.split("=", 1)
                    fields[key] = value
            name_result = run(["xdotool", "getwindowname", wid])
            name = name_result.stdout.strip() if name_result and name_result.returncode == 0 else ""
            if title not in name.lower():
                continue
            try:
                width = int(fields.get("WIDTH", "0"))
                height = int(fields.get("HEIGHT", "0"))
                x = int(fields.get("X", "0"))
                y = int(fields.get("Y", "0"))
            except ValueError:
                continue
            geom = "%d,%d %dx%d" % (x, y, width, height)
            consider(width * height, geom, wid, name)

if best is None:
    print("\t")
else:
    print("%s\t%s" % (best[1], best[2]))
PY
}

capture_is_image() {
  local path="$1"
  python3 - "$path" <<'PY'
import sys
try:
    header = open(sys.argv[1], "rb").read(8)
except OSError:
    sys.exit(1)
if header.startswith(b"\x89PNG\r\n\x1a\n") or header.startswith(b"\xff\xd8"):
    sys.exit(0)
sys.exit(1)
PY
}

capture_try_tool() {
  local tool="$1"
  local dest="$2"
  local geom="$3"
  local wid="$4"
  local fullscreen="$5"
  rm -f "$dest"
  case "$tool" in
    grim)
      if [[ "$fullscreen" -eq 0 && -n "$geom" ]]; then
        timeout 20 grim -g "$geom" "$dest" >/dev/null 2>&1 || true
        if [[ -s "$dest" ]] && capture_is_image "$dest"; then
          return 0
        fi
        rm -f "$dest"
      fi
      timeout 20 grim "$dest" >/dev/null 2>&1 || true
      ;;
    spectacle)
      timeout 20 spectacle -f -b -n -o "$dest" >/dev/null 2>&1 || true
      ;;
    gnome-screenshot)
      timeout 20 gnome-screenshot -f "$dest" >/dev/null 2>&1 || true
      ;;
    scrot)
      if [[ "$fullscreen" -eq 0 && -n "$geom" ]]; then
        local scrot_geom
        scrot_geom="${geom/ /,}"
        scrot_geom="${scrot_geom/x/,}"
        timeout 20 scrot -a "$scrot_geom" "$dest" >/dev/null 2>&1 || true
        if [[ -s "$dest" ]] && capture_is_image "$dest"; then
          return 0
        fi
        rm -f "$dest"
      fi
      timeout 20 scrot "$dest" >/dev/null 2>&1 || true
      ;;
    import)
      if [[ -n "$wid" && "$fullscreen" -eq 0 ]]; then
        timeout 20 import -window "$wid" "$dest" >/dev/null 2>&1 || true
      else
        timeout 20 import -window root "$dest" >/dev/null 2>&1 || true
      fi
      ;;
    *)
      return 1
      ;;
  esac
  local spins=0
  while [[ "$spins" -lt 8 ]]; do
    if [[ -s "$dest" ]] && capture_is_image "$dest"; then
      return 0
    fi
    spins=$((spins + 1))
    sleep 0.25
  done
  rm -f "$dest"
  return 1
}

capture_take_screenshot() {
  local dest="$1"
  local geom="$2"
  local wid="$3"
  local fullscreen="$4"
  local tool
  for tool in grim spectacle gnome-screenshot scrot import; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      continue
    fi
    if capture_try_tool "$tool" "$dest" "$geom" "$wid" "$fullscreen"; then
      printf '%s\n' "$tool"
      return 0
    fi
  done
  return 1
}

capture_record_metadata() {
  local meta_path="$1"
  local source_name="$2"
  local filename="$3"
  local shot_id="$4"
  local dest="$5"
  local tool="$6"
  local geom="$7"
  python3 - "$meta_path" "$source_name" "$filename" "$shot_id" "$dest" "$tool" "$geom" <<'PY'
import json
import sys
from datetime import datetime
from pathlib import Path

meta_path, source_name, filename, shot_id, dest, tool, geom = sys.argv[1:]
path = Path(dest)
data = path.read_bytes()
width = None
height = None
if len(data) >= 24 and data.startswith(b"\x89PNG\r\n\x1a\n"):
    width = int.from_bytes(data[16:20], "big")
    height = int.from_bytes(data[20:24], "big")
elif data.startswith(b"\xff\xd8"):
    index = 2
    limit = len(data)
    while index + 9 < limit:
        if data[index] != 0xFF:
            index += 1
            continue
        marker = data[index + 1]
        if marker in (0xC0, 0xC1, 0xC2):
            height = int.from_bytes(data[index + 5:index + 7], "big")
            width = int.from_bytes(data[index + 7:index + 9], "big")
            break
        if marker in (0xD8, 0xD9):
            index += 2
            continue
        if index + 4 > limit:
            break
        segment = int.from_bytes(data[index + 2:index + 4], "big")
        if segment < 2:
            break
        index += 2 + segment

meta_file = Path(meta_path)
meta = {}
if meta_file.exists():
    try:
        loaded = json.loads(meta_file.read_text(encoding="utf-8"))
    except json.JSONDecodeError:
        loaded = {}
    if isinstance(loaded, dict):
        meta = loaded
shots = meta.get("shots")
if not isinstance(shots, dict):
    shots = {}
now = datetime.now().astimezone().isoformat(timespec="seconds")
shots[filename] = {
    "id": shot_id,
    "filename": filename,
    "path": str(path),
    "width": width,
    "height": height,
    "bytes": path.stat().st_size,
    "timestamp": now,
    "tool": tool,
    "geometry": geom or None,
}
meta["source"] = source_name
meta["updated"] = now
meta["shots"] = shots
meta_file.parent.mkdir(parents=True, exist_ok=True)
meta_file.write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
if width and height:
    print("%dx%d" % (width, height))
else:
    print("unknown-size")
PY
}

# Returns 0 to capture, 10 to skip, 20 to quit.
capture_wait_for_shutter() {
  local countdown="$1"
  local hotkey="$2"
  local key=""
  local status=0
  if [[ -n "$countdown" ]]; then
    local left="$countdown"
    while [[ "$left" -gt 0 ]]; do
      echo "  Shutter in ${left}s. Enter or the hotkey captures now, s skips, q quits."
      key=""
      status=0
      # A timeout is expected. Do not let set -e treat it as a failure.
      read -r -n 1 -t 1 key || status=$?
      if [[ "$status" -eq 0 ]]; then
        if [[ "$key" == "s" || "$key" == "S" ]]; then
          return 10
        fi
        if [[ "$key" == "q" || "$key" == "Q" ]]; then
          return 20
        fi
        if [[ -n "$hotkey" && "$key" == "$hotkey" ]]; then
          return 0
        fi
        if [[ -z "$hotkey" && -z "$key" ]]; then
          return 0
        fi
        # Enter arrives as an empty read when -n 1 is not used. With -n 1,
        # Enter is often a carriage return or an empty result plus status 0.
        if [[ "$key" == $'\r' || "$key" == $'\n' ]]; then
          return 0
        fi
      elif [[ "$status" -lt 128 ]]; then
        # Not a timeout (no tty, or read failed). Still wait out the second.
        sleep 1
      fi
      left=$((left - 1))
    done
    return 0
  fi

  if [[ -n "$hotkey" ]]; then
    echo "  Press '${hotkey}' to capture, s to skip, q to quit."
  else
    echo "  Enter captures, s skips, q quits."
  fi
  local reply=""
  read -r reply || return 20
  case "$reply" in
    s|S|skip)
      return 10
      ;;
    q|Q|quit)
      return 20
      ;;
    *)
      if [[ -n "$hotkey" && "$reply" != "$hotkey" ]]; then
        echo "  That was not ${hotkey}. Capturing anyway."
      fi
      return 0
      ;;
  esac
}

capture_main() {
  local source_name="$1"
  local default_title="$2"
  local hint_field="$3"
  shift 3

  local overwrite=0
  local countdown=""
  local hotkey=""
  local only=""
  local start_at=""
  local root=""
  local title="$default_title"
  local title_set=0
  local fullscreen=0
  local list_only=0
  local manifest="${CAPTURE_DIR}/shots_manifest.json"

  while [[ $# -gt 0 ]]; do
    case "$1" in
      -h|--help)
        capture_usage "$source_name"
        exit 0
        ;;
      --overwrite)
        overwrite=1
        shift
        ;;
      --list)
        list_only=1
        shift
        ;;
      --fullscreen)
        fullscreen=1
        shift
        ;;
      --countdown)
        capture_require_value "$1" "${2-}"
        countdown="$2"
        shift 2
        ;;
      --countdown=*)
        countdown="${1#*=}"
        shift
        ;;
      --hotkey)
        capture_require_value "$1" "${2-}"
        hotkey="$2"
        shift 2
        ;;
      --hotkey=*)
        hotkey="${1#*=}"
        shift
        ;;
      --only)
        capture_require_value "$1" "${2-}"
        only="$2"
        shift 2
        ;;
      --only=*)
        only="${1#*=}"
        shift
        ;;
      --start-at)
        capture_require_value "$1" "${2-}"
        start_at="$2"
        shift 2
        ;;
      --start-at=*)
        start_at="${1#*=}"
        shift
        ;;
      --root)
        capture_require_value "$1" "${2-}"
        root="$2"
        shift 2
        ;;
      --root=*)
        root="${1#*=}"
        shift
        ;;
      --title)
        title="${2-}"
        title_set=1
        if [[ $# -lt 2 ]]; then
          echo "Missing a value for --title." >&2
          exit 2
        fi
        shift 2
        ;;
      --title=*)
        title="${1#*=}"
        title_set=1
        shift
        ;;
      --manifest)
        capture_require_value "$1" "${2-}"
        manifest="$2"
        shift 2
        ;;
      --manifest=*)
        manifest="${1#*=}"
        shift
        ;;
      *)
        echo "Unknown argument: $1" >&2
        capture_usage "$source_name" >&2
        exit 2
        ;;
    esac
  done

  # title_set is reserved so an explicit empty --title is not replaced later.
  if [[ "$title_set" -eq 0 && -z "$title" ]]; then
    title="$default_title"
  fi

  capture_need_python
  if [[ ! -f "$manifest" ]]; then
    echo "Manifest not found: ${manifest}" >&2
    exit 1
  fi

  if [[ -n "$countdown" ]]; then
    if [[ ! "$countdown" =~ ^[0-9]+$ || "$countdown" -lt 1 ]]; then
      echo "--countdown needs a whole number of seconds, 1 or more." >&2
      exit 2
    fi
  fi
  case "$hotkey" in
    enter|return) hotkey="" ;;
    space) hotkey=" " ;;
  esac
  if [[ "${#hotkey}" -gt 1 ]]; then
    echo "--hotkey takes one character, or enter, or space." >&2
    exit 2
  fi

  if [[ "$list_only" -eq 1 ]]; then
    capture_list_shots "$manifest"
    exit 0
  fi

  if [[ -z "$root" ]]; then
    root="$(capture_manifest_root "$manifest")"
  fi
  local out_dir="${root%/}/${source_name}"
  local meta_path="${out_dir}/metadata.json"

  local shot_text=""
  local py_status=0
  set +e
  shot_text="$(capture_shot_lines "$manifest" "$only" "$start_at")"
  py_status=$?
  set -e
  if [[ "$py_status" -ne 0 ]]; then
    exit "$py_status"
  fi
  if [[ -z "$shot_text" ]]; then
    echo "No shots matched. Nothing was captured."
    exit 0
  fi

  local total=0
  local line
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ -z "$line" ]] && continue
    total=$((total + 1))
  done <<< "$shot_text"

  echo "Saving ${source_name} shots to ${out_dir}"
  echo "Window title match: ${title:-<none>}"
  if [[ -n "$countdown" ]]; then
    echo "Countdown: ${countdown}s. Focus the game before it reaches zero."
  fi
  echo

  mkdir -p "$out_dir"

  local index=0
  local failed=0
  local shot_id filename dest geom wid tool size_text wait_status
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ -z "$line" ]] && continue
    shot_id="${line%%$'\t'*}"
    filename="${line#*$'\t'}"
    index=$((index + 1))
    dest="${out_dir}/${filename}"
    echo
    capture_print_card "$manifest" "$shot_id" "$hint_field" "$index" "$total"
    echo
    if [[ -f "$dest" && "$overwrite" -eq 0 ]]; then
      echo "  Keeping existing file: ${dest}"
      continue
    fi
    set +e
    capture_wait_for_shutter "$countdown" "$hotkey"
    wait_status=$?
    set -e
    if [[ "$wait_status" -eq 10 ]]; then
      echo "  Skipped ${filename}."
      continue
    fi
    if [[ "$wait_status" -eq 20 ]]; then
      echo "Stopped. Shots already saved were left in place."
      exit 0
    fi
    if [[ "$wait_status" -ne 0 ]]; then
      echo "  Could not read the shutter key." >&2
      exit 1
    fi

    local window_line
    window_line="$(capture_resolve_window "$title" "$fullscreen")"
    geom="${window_line%%$'\t'*}"
    wid="${window_line#*$'\t'}"
    wid="${wid%%$'\t'*}"
    if [[ -z "$geom" ]]; then
      echo "  No window matching '${title}'. Capturing the full screen."
      echo "  Focus the game. A window covering it will be in the picture."
    else
      echo "  Window region ${geom}."
    fi

    tool=""
    set +e
    tool="$(capture_take_screenshot "$dest" "$geom" "$wid" "$fullscreen")"
    local shot_status=$?
    set -e
    if [[ "$shot_status" -ne 0 || -z "$tool" || ! -s "$dest" ]]; then
      echo "  Capture failed for ${filename}. Tried grim, spectacle, gnome-screenshot, scrot, import." >&2
      rm -f "$dest"
      failed=$((failed + 1))
      continue
    fi
    size_text="$(capture_record_metadata "$meta_path" "$source_name" "$filename" "$shot_id" "$dest" "$tool" "$geom")"
    echo "  Saved ${dest} (${size_text}, ${tool})."
  done <<< "$shot_text"

  echo
  if [[ "$failed" -ne 0 ]]; then
    echo "${failed} shot(s) failed. The rest are in ${out_dir}." >&2
    exit 1
  fi
  echo "Done. Metadata: ${meta_path}"
}
