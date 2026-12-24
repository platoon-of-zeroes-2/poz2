#!/usr/bin/env bash
# Walk the 15-shot sheet and save POZ2 screenshots.
# Does not launch the client and does not send clicks or keystrokes to it.
set -euo pipefail
CAPTURE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=capture_lib.sh
source "$CAPTURE_DIR/capture_lib.sh"
capture_main poz2 "POZ2" poz2_hint "$@"
