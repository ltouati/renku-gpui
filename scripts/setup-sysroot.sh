#!/usr/bin/env bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Assembles a clean symlinked x86_64-unknown-haiku sysroot inside
# generated.x86_64/cross-tools-x86_64/sysroot from already-built RenkuOS
# objects and build_packages so Rust/Cargo can cross-compile without a full
# image repack.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
GEN="$REPO_ROOT/generated.x86_64"
SYSROOT="$GEN/cross-tools-x86_64/sysroot"
DEV_LIB="$SYSROOT/boot/system/develop/lib"
DEV_HDR="$SYSROOT/boot/system/develop/headers"
REL="$GEN/objects/haiku/x86_64/release"

mkdir -p "$DEV_LIB" "$DEV_HDR"

# 1. Core Haiku glue objects & system libraries
for obj in \
    "$REL/system/glue/arch/x86_64/crti.o" \
    "$REL/system/glue/arch/x86_64/crtn.o" \
    "$REL/system/glue/start_dyn.o" \
    "$REL/system/glue/init_term_dyn.o" \
    "$REL/system/glue/haiku_version_glue.o" \
    "$REL/system/libroot/libroot.so" \
    "$REL/kits/libbe.so" \
    "$REL/libs/bsd/libbsd.so" \
    "$REL/libs/gnu/libgnu.so" \
    "$REL/system/libnetwork/libnetwork.so"
do
    if [[ -f "$obj" ]]; then
        ln -sfn "$obj" "$DEV_LIB/$(basename "$obj")"
    fi
done

# 2. GCC runtime libraries (libgcc_s, libstdc++, libatomic, etc.)
GCC_LIBS="$(ls -d "$GEN"/build_packages/gcc_syslibs-[0-9]* 2>/dev/null | sort -V | tail -n 1 || true)"
if [[ -n "$GCC_LIBS" && -d "$GCC_LIBS/lib" ]]; then
    for f in "$GCC_LIBS"/lib/*; do
        ln -sfn "$f" "$DEV_LIB/$(basename "$f")"
    done
fi
GCC_DEVEL="$(ls -d "$GEN"/build_packages/gcc_syslibs_devel-* 2>/dev/null | sort -V | tail -n 1 || true)"
if [[ -n "$GCC_DEVEL" && -d "$GCC_DEVEL/develop/lib" ]]; then
    for f in "$GCC_DEVEL"/develop/lib/*; do
        base="$(basename "$f")"
        if [[ ! -e "$DEV_LIB/$base" ]]; then
            ln -sfn "$(readlink -f "$f" 2>/dev/null || echo "$f")" "$DEV_LIB/$base"
        fi
    done
fi

# 3. System headers (POSIX, OS, glibc/bsd)
for sub in os posix bsd gnu; do
    if [[ -d "$REPO_ROOT/headers/$sub" ]]; then
        ln -sfn "$REPO_ROOT/headers/$sub" "$DEV_HDR/$sub"
    fi
done
if [[ -d "$REPO_ROOT/headers/config" ]]; then
    ln -sfn "$REPO_ROOT/headers/config" "$DEV_HDR/config"
fi

echo "Sysroot ready at: $SYSROOT"
ls -la "$DEV_LIB" | head -n 20
