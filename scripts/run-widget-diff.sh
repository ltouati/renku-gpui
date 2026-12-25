#!/usr/bin/env bash
# Fast per-widget golden diff runner:
#   1. Cross-compiles renku-kit-diff for x86_64-unknown-haiku
#   2. Runs it headlessly on the target RenkuOS host (<0.5s, no screenshot/sleep)
#   3. Pulls gpui_sheet.ppm and generates per-widget MAE table + 2x contact sheet
set -euo pipefail

HOST="${RENKU_TARGET_HOST:-user@192.168.86.33}"
PORT="${RENKU_TARGET_PORT:-22}"
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GOLDENS_DIR="${1:-$REPO_ROOT/native-reference/renku-kit-goldens/golden}"
OUT_SHEET="${2:-$REPO_ROOT/widget_diff_sheet.png}"

cd "$REPO_ROOT"
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku -p renku-kit-gallery --bin renku-kit-diff
scp -q -P "$PORT" target/x86_64-unknown-haiku/release/renku-kit-diff "$HOST:/boot/home/renku-kit-diff"
ssh -p "$PORT" "$HOST" 'RENKU_HEADLESS_DUMP_PPM=/tmp/gpui_sheet.ppm /boot/home/renku-kit-diff'
scp -q -P "$PORT" "$HOST:/tmp/gpui_sheet.ppm" /tmp/gpui_sheet.ppm
python3 "$REPO_ROOT/scripts/compare_widgets.py" "$GOLDENS_DIR" /tmp/gpui_sheet.ppm "$OUT_SHEET"
