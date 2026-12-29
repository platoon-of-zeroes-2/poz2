#!/usr/bin/env bash
# Enable POZ2's tracked git hooks (.githooks/pre-commit and .githooks/pre-push).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
chmod +x "${ROOT}/.githooks/pre-commit" "${ROOT}/.githooks/pre-push"
git -C "${ROOT}" config core.hooksPath .githooks
echo "Installed POZ2 git hooks (core.hooksPath = .githooks)."
