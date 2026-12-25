#!/usr/bin/env bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Phase 0A.2 / 0B.1 smoke test runner:
# Cross-compiles renku-vulkan-smoke (multi-threaded std + flock + C-FFI + ash)
# for x86_64-unknown-haiku and executes it either inside a non-destructive
# (-snapshot) QEMU RenkuOS VM or against a live SSH target (--host).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="${RENKU_QEMU_IMAGE:-$REPO_ROOT/../haiku-nvmm/generated.x86_64/haiku-nightly.image}"
SSH_HOST=""
SSH_PORT="${RENKU_SSH_PORT:-22229}"
SSH_USER="${RENKU_SSH_USER:-user}"
TIMEOUT_SEC="${RENKU_QEMU_TIMEOUT:-90}"
SMOKE_ARGS=""

usage() {
    cat <<'EOF'
Usage: run-qemu-smoke.sh [options]
  --image <path>      RenkuOS disk image booted with -snapshot in QEMU
  --host <user@ip>    Run directly over SSH against a live RenkuOS host (skips QEMU)
  --port <port>       SSH port (default: 22229 for QEMU, 22 when --host is set)
  --timeout <sec>     QEMU boot timeout in seconds (default: 90)
  --allow-no-vulkan   Pass --allow-no-vulkan if the QEMU image lacks Vulkan ICDs
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --image) IMAGE="$2"; shift 2 ;;
        --host) SSH_HOST="$2"; SSH_PORT="22"; shift 2 ;;
        --port) SSH_PORT="$2"; shift 2 ;;
        --timeout) TIMEOUT_SEC="$2"; shift 2 ;;
        --allow-no-vulkan) SMOKE_ARGS="--allow-no-vulkan"; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

cd "$REPO_ROOT"
echo "=== 1. Cross-compiling renku-vulkan-smoke for x86_64-unknown-haiku ==="
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku -p renku-vulkan-smoke
BIN="$REPO_ROOT/target/x86_64-unknown-haiku/release/renku-vulkan-smoke"

run_over_ssh() {
    local target="$1"
    local port="$2"
    local ssh_opts=(-o BatchMode=yes -o ConnectTimeout=5 -o LogLevel=ERROR -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null)
    local remote_bin
    remote_bin="$(ssh "${ssh_opts[@]}" -p "$port" "$target" 'mktemp /tmp/renku_smoke.XXXXXX')"
    scp -q "${ssh_opts[@]}" -P "$port" "$BIN" "${target}:${remote_bin}"
    set +e
    ssh "${ssh_opts[@]}" -p "$port" "$target" "chmod +x '$remote_bin' && '$remote_bin' $SMOKE_ARGS; rc=\$?; rm -f '$remote_bin'; exit \$rc"
    local rc=$?
    set -e
    return "$rc"
}

if [[ -n "$SSH_HOST" ]]; then
    echo "=== 2. Running smoke binary on live RenkuOS host ($SSH_HOST:$SSH_PORT) ==="
    run_over_ssh "$SSH_HOST" "$SSH_PORT"
    exit 0
fi

if [[ ! -f "$IMAGE" ]]; then
    echo "ERROR: QEMU image not found: $IMAGE" >&2
    exit 1
fi

SERIAL_LOG="$(mktemp /tmp/renku-rust-qemu-smoke.XXXXXX.log)"
QEMU_PID=""
cleanup() {
    if [[ -n "$QEMU_PID" ]] && kill -0 "$QEMU_PID" 2>/dev/null; then
        kill "$QEMU_PID" 2>/dev/null || true
        wait "$QEMU_PID" 2>/dev/null || true
    fi
    rm -f "$SERIAL_LOG"
}
trap cleanup EXIT

KVM_ARGS=(-machine q35,accel=tcg -cpu Haswell)
if [[ -r /dev/kvm && -w /dev/kvm ]]; then
    KVM_ARGS=(-machine q35,accel=kvm -cpu host)
fi

FMT="raw"
[[ "$IMAGE" == *.qcow2 ]] && FMT="qcow2"

echo "=== 2. Booting RenkuOS QEMU (-snapshot) for toolchain smoke test ==="
qemu-system-x86_64 \
    "${KVM_ARGS[@]}" \
    -m 2G \
    -smp 2 \
    -snapshot \
    -drive "if=none,id=boot,file=$IMAGE,format=$FMT" \
    -device ide-hd,drive=boot,bus=ide.0 \
    -device e1000e,netdev=net0 \
    -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:${SSH_PORT}-:22" \
    -display none \
    -serial "file:${SERIAL_LOG}" \
    -monitor none &
QEMU_PID=$!

START_TS="$(date +%s)"
SSH_OPTS=(-o BatchMode=yes -o ConnectTimeout=2 -o LogLevel=ERROR -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null)

while kill -0 "$QEMU_PID" 2>/dev/null; do
    ELAPSED="$(( $(date +%s) - START_TS ))"
    if grep -Eq '(PANIC:|kdebug>|Welcome to Kernel Debugging Land)' "$SERIAL_LOG" 2>/dev/null; then
        echo "FAIL: Kernel panic / KDL detected in QEMU serial log at ${ELAPSED}s" >&2
        tail -n 30 "$SERIAL_LOG" >&2
        exit 1
    fi
    if [[ "$ELAPSED" -ge 8 ]] && ssh "${SSH_OPTS[@]}" -p "$SSH_PORT" "${SSH_USER}@127.0.0.1" true 2>/dev/null; then
        echo "  QEMU guest SSH ready at ${ELAPSED}s; executing smoke binary..."
        run_over_ssh "${SSH_USER}@127.0.0.1" "$SSH_PORT"
        echo "=== PASS: QEMU toolchain smoke test succeeded with zero KDL/panic ==="
        exit 0
    fi
    if [[ "$ELAPSED" -ge "$TIMEOUT_SEC" ]]; then
        echo "FAIL: QEMU guest SSH did not become reachable within ${TIMEOUT_SEC}s" >&2
        tail -n 30 "$SERIAL_LOG" >&2
        exit 1
    fi
    sleep 2
done

echo "FAIL: QEMU exited unexpectedly" >&2
tail -n 30 "$SERIAL_LOG" >&2
exit 1
