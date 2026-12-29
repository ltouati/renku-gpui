# Canonical GitHub Actions CI, QEMU E2E & Release Workflow Template

Every new RenkuOS GPUI app must be hosted under `ltouati/Renku<AppName>` and include `.github/workflows/ci.yml` implementing the **4-job cached pipeline** below plus `tests/e2e/run-e2e.sh`:

1. `test-and-lint` (parallel) — Host unit/integration tests via `ltouati/renku-gpui/.github/actions/rust-test-summary@main` (publishes the full per-test `✅`/`❌`/`⏭️` Rust test list directly to `$GITHUB_STEP_SUMMARY`), `clippy --all-targets -D warnings`, SPDX headers, `#![forbid(unsafe_code)]`, `embed-rdef.py --self-test`, and 5-locale `.catkeys` parity validation.
2. `package-renku-x86_64` (parallel) — Cross-compile in the pinned `ghcr.io/renkuos/cross-compiler` container with cached `~/.rustup` + `~/.cargo/bin`, `Swatinem/rust-cache@v2` (`cache-bin: false`), and `CARGO_UNSTABLE_CHECKSUM_FRESHNESS=true` (preserving `-Z build-std` cache), auto-increment semver from git tags, package `.hpkg` + `.sha256`, and upload artifacts.
3. `qemu-e2e` — Calls the shared reusable workflow `ltouati/renku-gpui/.github/workflows/qemu-e2e.yml@main` (`permissions: contents: write`) to boot the rolling `ci-qemu-x86_64` RenkuOS image (`renku-reverse-venus`), install the built `.hpkg`, run `tests/e2e/run-e2e.sh`, publish captured PNGs to the rolling single-commit `e2e-screenshots` orphan branch, and render the E2E `✅`/`❌` table + clickable inline screenshot gallery + `qemu-e2e-artifacts` download link in `$GITHUB_STEP_SUMMARY`.
4. `publish-release` — Gated on `needs: [test-and-lint, package-renku-x86_64, qemu-e2e]`; verifies `.sha256`, creates & pushes `v<VERSION>` tag, and publishes the GitHub Release consumed by `renku-auto-update`.

## Placeholders to Replace

- `<AppName>` — e.g. `Preview`, `Cast`, `Capture`, `Passwords`
- `<crate-name>` — e.g. `renku-preview`, `renku-passwords`
- `<pkg_name>` — e.g. `renku_preview`, `renku_passwords`
- `<app-signature>` — e.g. `application/x-vnd.RenkuOS-Preview`

## `.github/workflows/ci.yml`

```yaml
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT

name: CI

on:
  push:
    branches: [main]
    tags:
      - "v[0-9]*.[0-9]*.[0-9]*"
  pull_request:
    branches: [main]
  workflow_dispatch:

permissions:
  contents: read

concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

env:
  CARGO_TERM_COLOR: always
  CARGO_INCREMENTAL: 0
  CARGO_UNSTABLE_CHECKSUM_FRESHNESS: true

jobs:
  test-and-lint:
    name: Host Unit Tests, Clippy & Packaging Checks
    runs-on: ubuntu-latest
    steps:
      - name: Checkout repository
        uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4
        with:
          persist-credentials: false

      - name: Cache pinned nightly toolchain
        uses: actions/cache@0057852bfaa89a56745cba8c7296529d2fc39830 # v4
        with:
          path: ~/.rustup/toolchains/nightly-*
          key: rustup-nightly-${{ runner.os }}-${{ hashFiles('rust-toolchain.toml') }}

      - name: Install pinned nightly toolchain & clippy
        run: |
          rustup show
          rustup component add clippy

      - name: Cache Cargo registry and target
        uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2

      - name: Run unit tests
        uses: ltouati/renku-gpui/.github/actions/rust-test-summary@main
        with:
          command: cargo test --locked --workspace --target x86_64-unknown-linux-gnu
          title: Rust Tests (Renku<AppName>)

      - name: Run Clippy (-D warnings)
        run: cargo clippy --locked --workspace --target x86_64-unknown-linux-gnu --all-targets -- -D warnings

      - name: Validate SPDX headers, packaging scripts, and .catkeys catalogs
        run: |
          set -euo pipefail
          while IFS= read -r f; do
            head -n 5 "$f" | grep -q 'SPDX-License-Identifier' || { echo "Missing SPDX: $f"; exit 1; }
          done < <(git ls-files | grep -E '\.(rs|cpp|c|h|sh|py)$')
          grep -q '^#!\[forbid(unsafe_code)\]' src/main.rs
          grep -q '^#!\[forbid(unsafe_code)\]' src/lib.rs
          bash -n scripts/build-hpkg.sh
          bash -n tests/e2e/run-e2e.sh
          python3 scripts/embed-rdef.py --self-test
          test -f packaging/PackageInfo.in
          test -f packaging/Renku<AppName>.rdef
          python3 - << 'PY'
          import pathlib
          catalogs = sorted(pathlib.Path("data/catalogs").glob("*.catkeys"))
          assert len(catalogs) == 5, f"expected 5 catalogs, found {len(catalogs)}"
          keys_by_loc = {}
          for path in catalogs:
              lines = path.read_text(encoding="utf-8").splitlines()
              assert lines and "<app-signature>" in lines[0]
              seen = set()
              for lineno, line in enumerate(lines[1:], start=2):
                  assert line.strip() != "", f"{path}:{lineno}: blank line"
                  parts = line.split("\t")
                  assert len(parts) == 4, f"{path}:{lineno}: expected 4 columns"
                  assert parts[3].strip() != "", f"{path}:{lineno}: empty translation"
                  assert parts[0] not in seen, f"{path}:{lineno}: duplicate key"
                  seen.add(parts[0])
              keys_by_loc[path.name] = seen
          en_keys = keys_by_loc["en.catkeys"]
          for name, keys in keys_by_loc.items():
              assert keys == en_keys, f"{name}: key mismatch"
          print(f"[OK] Validated {len(catalogs)} catalogs ({len(en_keys)} keys each)")
          PY

  package-renku-x86_64:
    name: Cross-Build & Package RenkuOS x86_64 .hpkg
    runs-on: ubuntu-latest
    outputs:
      version: ${{ steps.version.outputs.version }}
      tag: ${{ steps.version.outputs.tag }}
    defaults:
      run:
        shell: bash
    container:
      image: ghcr.io/renkuos/cross-compiler:x86_64-33d46bf5c300bd34cd07c596431e4545c754ac03@sha256:7bd56609399fe7f34b907ae06d4f42f2eceb1ffe8c0cf5fd749671d8dc376b53
    steps:
      - name: Checkout repository
        uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4
        with:
          fetch-depth: 0
          persist-credentials: false

      - name: Determine package version
        id: version
        run: |
          set -euo pipefail
          git config --global --add safe.directory "$GITHUB_WORKSPACE"
          LATEST_TAG="$(git tag -l --sort=-v:refname | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | head -n 1 || true)"
          EXACT_TAG="$(git tag --points-at HEAD --sort=-v:refname | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | head -n 1 || true)"
          if [[ -n "$EXACT_TAG" ]]; then
            VERSION="${EXACT_TAG#v}"
          elif [[ -z "$LATEST_TAG" ]]; then
            VERSION="0.1.0"
          else
            VER_NO_V="${LATEST_TAG#v}"
            IFS='.' read -r MAJOR MINOR PATCH <<< "$VER_NO_V"
            VERSION="$((10#$MAJOR)).$((10#$MINOR)).$((10#$PATCH + 1))"
          fi
          echo "version=${VERSION}" >> "$GITHUB_OUTPUT"
          echo "tag=v${VERSION}" >> "$GITHUB_OUTPUT"

      - name: Cache cross-build Rust toolchain
        id: rustup-cache
        uses: actions/cache@0057852bfaa89a56745cba8c7296529d2fc39830 # v4
        with:
          path: |
            ~/.rustup
            ~/.cargo/bin
          key: rustup-cross-v2-x86_64-${{ hashFiles('rust-toolchain.toml') }}

      - name: Install pinned Rust nightly (verified rustup-init)
        if: steps.rustup-cache.outputs.cache-hit != 'true'
        env:
          DEBIAN_FRONTEND: noninteractive
          RUSTUP_INIT_VERSION: "1.28.2"
          RUSTUP_INIT_SHA256: "20a06e644b0d9bd2fbdbfd52d42540bdde820ea7df86e92e533c073da0cdd43c"
        run: |
          set -euo pipefail
          CHANNEL="$(sed -n 's/^channel *= *"\([^"]*\)"/\1/p' rust-toolchain.toml)"
          TMP_RUSTUP="$(mktemp -d)"
          trap 'rm -rf "$TMP_RUSTUP"' EXIT
          curl -fsSL --proto '=https' --tlsv1.2 --proto-redir '=https' --max-redirs 5 \
            -o "${TMP_RUSTUP}/rustup-init" \
            "https://static.rust-lang.org/rustup/archive/${RUSTUP_INIT_VERSION}/x86_64-unknown-linux-gnu/rustup-init"
          printf '%s  %s\n' "${RUSTUP_INIT_SHA256}" "${TMP_RUSTUP}/rustup-init" | sha256sum -c -
          chmod 0755 "${TMP_RUSTUP}/rustup-init"
          "${TMP_RUSTUP}/rustup-init" -y --default-toolchain "${CHANNEL}" --profile minimal
          "$HOME/.cargo/bin/rustup" component add rust-src

      - name: Add Cargo bin to PATH
        run: echo "$HOME/.cargo/bin" >> "$GITHUB_PATH"

      - name: Cache Cargo registry and cross target
        uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2
        with:
          shared-key: renku-x86_64-cross
          cache-targets: true
          cache-bin: false

      - name: Cross-compile Renku<AppName> for RenkuOS x86_64
        env:
          RENKU_CROSS_TOOLS: /tools/cross-tools-x86_64
          HAIKU_SYSROOT: /tools/cross-tools-x86_64/sysroot
          CC_x86_64_unknown_haiku: /tools/cross-tools-x86_64/bin/x86_64-unknown-haiku-gcc
          CXX_x86_64_unknown_haiku: /tools/cross-tools-x86_64/bin/x86_64-unknown-haiku-g++
          AR_x86_64_unknown_haiku: /tools/cross-tools-x86_64/bin/x86_64-unknown-haiku-gcc-ar
          CARGO_TARGET_X86_64_UNKNOWN_HAIKU_LINKER: /tools/cross-tools-x86_64/bin/x86_64-unknown-haiku-gcc
          CARGO_TARGET_X86_64_UNKNOWN_HAIKU_AR: /tools/cross-tools-x86_64/bin/x86_64-unknown-haiku-gcc-ar
          CARGO_TARGET_X86_64_UNKNOWN_HAIKU_RUSTFLAGS: "--cfg vulkan -C link-arg=--sysroot=/tools/cross-tools-x86_64/sysroot -C link-arg=-L/system/develop/lib -C link-arg=-L/system/lib -C link-arg=-Wl,-rpath-link,/system/lib"
        run: |
          set -euo pipefail
          cargo build --locked --workspace -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku

      - name: Package RenkuOS .hpkg & SHA-256 checksum
        env:
          VERSION: ${{ steps.version.outputs.version }}
          PACKAGE_TOOL: /usr/bin/package
          HAIKU_SYSROOT: /tools/cross-tools-x86_64/sysroot
          CXX_x86_64_unknown_haiku: /tools/cross-tools-x86_64/bin/x86_64-unknown-haiku-g++
        run: |
          set -euo pipefail
          mkdir -p /boot && ln -sfn /system /boot/system
          if [[ ! -e /system/data/licenses/MIT ]]; then
            mkdir -p /system/data/licenses && touch /system/data/licenses/MIT
          fi
          python3 - << 'PY'
          import os, re, shutil, subprocess
          pkg = shutil.which("package") or "/usr/bin/package"
          bins = [pkg]
          out = subprocess.check_output(["ldd", pkg], text=True, stderr=subprocess.DEVNULL)
          for m in re.findall(r"=>\s+(/\S+)", out):
              if os.path.isfile(m):
                  bins.append(m)
          paths = set()
          for b in bins:
              with open(b, "rb") as fh:
                  data = fh.read()
              for m in re.findall(rb'/[A-Za-z0-9_./-]+/system/data\x00', data):
                  paths.add(m.rstrip(b'\x00').decode('utf-8', errors='ignore'))
          for raw in sorted(paths):
              if "/../" in raw:
                  os.makedirs(raw.split("/../", 1)[0], exist_ok=True)
              norm = os.path.normpath(raw)
              if norm != "/system/data" and not os.path.exists(norm):
                  os.makedirs(os.path.dirname(norm), exist_ok=True)
                  os.symlink("/system/data", norm)
          PY
          ./scripts/build-hpkg.sh
          HPKG_NAME="<pkg_name>-${VERSION}-1-x86_64.hpkg"
          (cd dist && sha256sum -- "${HPKG_NAME}" > "${HPKG_NAME}.sha256")
          cat "dist/${HPKG_NAME}.sha256"

      - name: Upload RenkuOS x86_64 .hpkg artifact
        uses: actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02 # v4
        with:
          name: <crate-name>-x86_64-hpkg
          path: |
            dist/<pkg_name>-${{ steps.version.outputs.version }}-1-x86_64.hpkg
            dist/<pkg_name>-${{ steps.version.outputs.version }}-1-x86_64.hpkg.sha256
          if-no-files-found: error

  qemu-e2e:
    name: QEMU E2E (RenkuOS renku-reverse-venus)
    needs: package-renku-x86_64
    permissions:
      contents: write
    uses: ltouati/renku-gpui/.github/workflows/qemu-e2e.yml@main
    with:
      hpkg_artifact: <crate-name>-x86_64-hpkg
      e2e_script: tests/e2e/run-e2e.sh
      # Optional inputs when needed:
      # mocks: localsend,airplay,castv2,ipp,mdns
      # hostfwd: tcp::15331-:53317
      # companion_repos: ltouati/RenkuMdns

  publish-release:
    name: Tag & Publish GitHub Release
    needs: [test-and-lint, package-renku-x86_64, qemu-e2e]
    concurrency:
      group: release-publish-<crate-name>
      cancel-in-progress: false
    if: >-
      (github.event_name == 'push' || github.event_name == 'workflow_dispatch')
      && (github.ref == 'refs/heads/main' || startsWith(github.ref, 'refs/tags/v'))
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - name: Checkout repository
        uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4
        with:
          fetch-depth: 0

      - name: Download .hpkg artifact
        uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4
        with:
          name: <crate-name>-x86_64-hpkg
          path: dist

      - name: Tag & publish GitHub Release
        env:
          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          TAG: ${{ needs.package-renku-x86_64.outputs.tag }}
          VERSION: ${{ needs.package-renku-x86_64.outputs.version }}
        run: |
          set -euo pipefail
          HPKG_NAME="<pkg_name>-${VERSION}-1-x86_64.hpkg"
          HPKG_PATH="dist/${HPKG_NAME}"
          SHA_PATH="dist/${HPKG_NAME}.sha256"
          (cd dist && sha256sum -c -- "${HPKG_NAME}.sha256")
          SHA256="$(awk '{print $1}' "${SHA_PATH}")"

          git fetch --tags origin
          HEAD_COMMIT="$(git rev-parse HEAD)"
          if git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null; then
            TAG_COMMIT="$(git rev-list -n 1 "refs/tags/${TAG}")"
            if [[ "$TAG_COMMIT" != "$HEAD_COMMIT" ]]; then
              echo "Error: tag ${TAG} already points to ${TAG_COMMIT}" >&2
              exit 1
            fi
          else
            git config user.name "github-actions[bot]"
            git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
            git tag -a "$TAG" -m "Release ${TAG}"
            git push origin "refs/tags/${TAG}"
          fi

          if gh release view "$TAG" >/dev/null 2>&1; then
            echo "Error: GitHub Release ${TAG} already exists" >&2
            exit 1
          fi

          gh release create "$TAG" "${HPKG_PATH}" "${SHA_PATH}" \
            --title "Renku<AppName> ${VERSION}" \
            --generate-notes \
            --notes "$(printf 'Automated RenkuOS `x86_64` release of `%s`.\n\n**SHA-256:** `%s`\n' "$HPKG_NAME" "$SHA256")"
```

## Canonical `tests/e2e/run-e2e.sh` Skeleton

Every test case uses the `e2e_run`, `e2e_wait_proc`, `e2e_screenshot`, and `e2e_kill_app` helpers injected by `renku-gpui/scripts/run-qemu-e2e.sh` (which stream `▶ Running` / `✓ PASS` / `✗ FAIL` to logs & serial, sync `cases.tsv`, and publish all captured PNGs to `e2e-screenshots`):

```bash
#!/bin/bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT

set -euo pipefail

# Avoid Haiku's /tmp symlink when production code checks symlink_metadata(parent).
WORK="/boot/system/cache/tmp/<app>_e2e"
rm -rf "$WORK" && mkdir -p "$WORK"

case_cli_and_smoke() {
  test -x /boot/system/apps/<AppName>
  /boot/system/bin/<crate-name> --help
}

case_gui_light_and_dark_fr() {
  /boot/system/apps/<AppName> --light < /dev/null > /tmp/<app>_light.log 2>&1 &
  PID=$!
  e2e_wait_proc "apps/<AppName>" 15
  sleep 2.5
  e2e_screenshot <app>_light_en
  kill -0 "$PID"
  e2e_kill_app "apps/<AppName>"
  wait "$PID" 2>/dev/null || true

  /boot/system/apps/<AppName> --dark --locale fr < /dev/null > /tmp/<app>_dark_fr.log 2>&1 &
  PID=$!
  e2e_wait_proc "apps/<AppName>" 15
  sleep 2.5
  e2e_screenshot <app>_dark_fr
  kill -0 "$PID"
  e2e_kill_app "apps/<AppName>"
  wait "$PID" 2>/dev/null || true
}

e2e_run "CLI --help & binary installation" case_cli_and_smoke
e2e_run "GUI Light EN & Dark FR rendering" case_gui_light_and_dark_fr
```
