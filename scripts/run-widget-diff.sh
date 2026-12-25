#!/usr/bin/env bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Fast per-widget golden diff runner:
#   1. Cross-compiles renku-kit-diff for x86_64-unknown-haiku
#   2. Runs it headlessly on the target RenkuOS host (<0.5s, no screenshot/sleep)
#   3. Pulls the rendered PPM sheet and generates per-widget exact/MAE table + 2x contact sheet
set -euo pipefail

HOST="${RENKU_TARGET_HOST:-user@192.168.86.33}"
PORT="${RENKU_TARGET_PORT:-22}"
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GOLDENS_DIR="${1:-$REPO_ROOT/native-reference/renku-kit-goldens/golden}"
OUT_SHEET="${2:-$REPO_ROOT/widget_diff_sheet.png}"

LOCAL_PPM="$(mktemp /tmp/renku_gpui_sheet.XXXXXX.ppm)"
REMOTE_PPM=""
cleanup() {
    rm -f "$LOCAL_PPM"
    if [[ -n "$REMOTE_PPM" ]]; then
        ssh -p "$PORT" "$HOST" "rm -f '$REMOTE_PPM'" 2>/dev/null || true
    fi
}
trap cleanup EXIT

cd "$REPO_ROOT"
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku -p renku-kit-gallery --bin renku-kit-diff
scp -q -P "$PORT" target/x86_64-unknown-haiku/release/renku-kit-diff "$HOST:/boot/home/renku-kit-diff"
REMOTE_PPM="$(ssh -p "$PORT" "$HOST" 'mktemp /tmp/renku_gpui_sheet.XXXXXX.ppm')"
ssh -p "$PORT" "$HOST" "RENKU_HEADLESS_DUMP_PPM='$REMOTE_PPM' /boot/home/renku-kit-diff"
scp -q -P "$PORT" "$HOST:$REMOTE_PPM" "$LOCAL_PPM"
python3 "$REPO_ROOT/scripts/compare_widgets.py" "$GOLDENS_DIR" "$LOCAL_PPM" "$OUT_SHEET"
