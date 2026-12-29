---
name: create-renku-app
description: >-
  End-to-end guide for creating, styling, securing, localizing, cross-compiling,
  packaging (.hpkg), hosting under ltouati/ with full CI/Release workflows, and
  live-hardware E2E testing a new native RenkuOS GPUI application built on
  renku-gpui (renku-kit, gpui-renku, renku-window). Use when scaffolding a new
  RenkuOS desktop app, adding native Haiku menus, dialogs, HVIF icons, MIME
  associations, CI pipelines, or deploying/testing an app on Haiku.
---

# Create a RenkuOS GPUI Application (`create-renku-app`)

Use this skill whenever creating a new native desktop application for RenkuOS using `renku-gpui` (`gpui-renku`, `renku-kit`, `renku-window`).

- For detailed Haiku/GPUI gotchas, security primitives, and the live-hardware E2E harness, see [references/pitfalls-and-e2e.md](./references/pitfalls-and-e2e.md).
- For the canonical 4-job cached GitHub Actions CI + QEMU E2E + `.hpkg` packaging + GitHub Release workflow template (with Rust/E2E test summaries and linked screenshot gallery), see [references/ci-workflow-template.md](./references/ci-workflow-template.md).

## 1. Mockup-First Design, Repository, GitHub Hosting, Naming & Architecture Conventions

- **Mockup-First Design Gate (Required for New Apps):**
  - Before scaffolding code for any new RenkuOS desktop app, generate **BeOS + Apple-craft Nano Banana concept mockups** (main window plus any secondary floating overlay or key modal, referencing an approved sister BeOS mockup for chrome consistency, with **no app icon in the top bar**), present them in a `RequestFeedback: true` artifact, and get user approval first.
- **GitHub Repository & Complete `README.md` (Required):**
  - Always create the repository under the `ltouati/` GitHub namespace as `ltouati/Renku<AppName>` (e.g. `ltouati/RenkuPreview`, `ltouati/RenkuCast`):
    ```bash
    gh repo create ltouati/Renku<AppName> --public --source=. --remote=origin
    ```
  - Always include `.github/workflows/ci.yml` from [references/ci-workflow-template.md](./references/ci-workflow-template.md) with all 4 jobs (parallel `test-and-lint` using `rust-test-summary`, cached `package-renku-x86_64`, `qemu-e2e` with linked `e2e-screenshots` gallery, and gated `publish-release` publishing `<pkg>-<ver>-1-x86_64.hpkg` + `.sha256` GitHub Releases) plus `tests/e2e/run-e2e.sh`, and register the app in `renku-auto-update`.
  - **Mandatory Complete `README.md`:** Never ship an app with a missing or skeleton `README.md`. Include a CI status badge, clickable live QEMU screenshots linked from the `e2e-screenshots` branch (Light/EN, Dark/FR, and key secondary surfaces), full feature & security overview, keyboard shortcuts table, CLI usage examples, `renku-auto-update` + `pkgman` installation, build/test/packaging/E2E commands, project layout, and MIT license.
- **Naming:**
  - Repo / crate name: `renku-<app>` (e.g. `renku-preview`, `renku-cast`)
  - Package name: `renku_<app>` (`renku_preview-0.1.0-1-x86_64.hpkg`)
  - User-facing binary & window title: **plain name without `"Renku"` prefix** (`Preview`, `Cast`, `Capture`, `Console`) installed in `apps/<AppName>` with CLI symlink `bin/renku-<app>` and Deskbar entry `data/deskbar/menu/Applications/<AppName>`.
  - App signature: `application/x-vnd.RenkuOS-<AppName>`.
- **License & Safety:**
  - MIT license (`LICENSE` + `// SPDX-License-Identifier: MIT` at top of every source file). Never link GPL code into a Rust crate; invoke optional GPL tools as external companion binaries.
  - `#![forbid(unsafe_code)]` at crate root (isolate any unavoidable OS/FFI calls into a tiny dedicated workspace sub-crate).
  - Zero `Arc<Mutex<...>>` — use message channels, atomics, or GPUI single-threaded entity ownership.
- **Toolchain & Dependencies:**
  - Pin `rust-toolchain.toml` (`channel = "nightly-2026-11-03"`, `components = ["rust-src", "clippy"]`).
  - Configure `.cargo/config.toml` for `[target.x86_64-unknown-haiku]` with `"--cfg", "vulkan"` and Haiku cross-sysroot linker flags.
  - Depend on `gpui-renku`, `renku-kit`, and `renku-window` from `https://github.com/ltouati/renku-gpui` (`branch = "main"`).

## 2. Native Haiku UI Craft (`renku-kit`)

1. **Prefer a Menu Bar over button clutter:**
   - Use `renku_kit::{MenuBarState, TopMenu, MenuItem, renku_menu_bar_interactive, renku_menu_bar_with_submenus, renku_menu_bar_backdrop}` for document/tool apps (compact Haiku 4-menu style: `File | Edit | View | Tools`), using `MenuItem::Submenu` for cascading submenus (e.g., `File → Open Recent ▸` backed by a 10-item MRU persisted via `renku_kit::os_util`), CJK-safe width sizing, and all-button backdrop dismissal.
   - Pair every menu entry with a single command enum (`enum AppCmd`) so menu actions and keyboard shortcuts share one dispatch path (zero fragile index matching).
   - Display Haiku `Alt+` shortcut hints (`Alt+O`, `Alt+P`, `Alt+W`, `Alt+Z`, `Alt+Q`) while accepting **both** `Alt` and `Ctrl`/`Cmd` in `on_key_down`.
   - **Never rely on missing font glyphs (`✓`, `←`, `→`)** — Haiku's Noto Sans renders tofu (`▯`). Use `renku-kit`'s AA vector sprites (`AaCanvas`) for marks/arrows and ASCII labels (`Left`, `Right`) for navigation shortcuts.
   - **Native Haiku Printing (`renku_window::print`):** For printable apps, wire `File → Page Setup…` and `File → Print…` (`Alt+P`) through `renku_window`'s `BPrintJob` bridge on `cx.background_executor()` with an `Arc<AtomicBool>` quit-cancellation flag and single-parse PDF spooling.
2. **Modals, Scrollbars & Theme Contrast:**
   - Use `renku_kit::dialog::{DialogSpec, DialogAction, renku_dialog_modal_animated}` for custom modal dialogs (inputs, PIN prompts, confirmations).
   - Use `renku_kit::scrollbar::{ScrollBarState, renku_vertical_scrollbar}` for scrollable lists.
   - Derive muted/disabled text colors via `renku_kit::theme::lerp_color(fg, bg, t)` (never `tint_color`), verifying both `--light` and `--dark`.
3. **Window Bounds, Focus & Keyboard Input:**
   - Query `cx.primary_display()` (backed by `renku_window::query_desktop_layout()`) and clamp initial window bounds inside the display minus titlebar/Deskbar so 1024×768 screens never clip.
   - Implement `Focusable` on the root view and ensure `window.focus(&self.focus_handle, cx)` in `new()` and `render()`.
   - Check `event.keystroke.key_char` before `event.keystroke.key` (and handle `numpad0..numpad9`) so non-US/AZERTY keyboards work reliably.
4. **Animations & GPU Atlas Hygiene:**
   - Use `renku_kit::animation` (`RenkuAnimateExt`, `Animated<T>`, `with_animation`, `Motion::snappy()` / `ease_out`).
   - Always honor `cx.reduce_motion()`.
   - When swapping dynamic `RenderImage`s (video frames, animated rotations, live previews), **always call `window.drop_image(prev)`** to reclaim GPU atlas space.
5. **Progressive Disclosure & Empty States:**
   - Never ship fake/built-in sample documents; launch Haiku's native `/boot/system/bin/filepanel` when opened with no file.
   - Show tab bars only when 2+ documents are open (with per-tab `×` close); auto-open sidebars only for multi-page documents.
6. **Zero-Reflow Text Editing, Selection & Copy/Paste:**
   - **Never render a caret or selection highlight inline as a flex/flow sibling between split text spans** — doing so shifts text by 2 px and reflows wrapped lines on every arrow key.
   - Instead, soft-wrap logical lines into `VisualRow`s, shape visible rows via GPUI `window.text_system().shape_line(...)`, map pointer coordinates with `closest_index_for_x(...)` / `x_for_index(...)`, and draw selection highlights and the caret as zero-width `.absolute()` overlays on unsplit row text.
   - Ship complete clipboard & selection support from `v0.1.0`: click-to-place, double-click word select, mouse-drag selection, `Shift+Arrows/Home/End/PageUp/PageDown`, `Alt+A` Select All, `Alt+X` Cut, `Alt+C` Copy, and `Alt+V` Paste replacing selection.
   - Make **rendered/preview panes selectable and copyable too** (clickable blocks highlighted on selection + `Alt+C` copying clean plain text; when in Preview-only mode, ignore hidden editor selection). Route all clipboard reads and writes through multiline ANSI/BiDi sanitization.
7. **Native Right-Click Contextual Menus & Clean Surface Chrome:**
   - Provide native right-click context menus (`renku_kit::renku_popup_menu_items`) on every primary content surface (editor, preview/viewer, sidebar/list cards) dispatched through the same `AppCmd` enum as the top menu bar.
   - Mount the dismiss backdrop as `.absolute().inset_0().occlude()` stopping propagation on `Left`, `Right`, and `Middle` mouse buttons, guard non-finite pointer coordinates, and clear transient menu/selection/drag state on view or document switches.
   - Keep list cards and chrome human-readable: strip raw markup (`**`, `` ` ``, `#`) from card titles/snippets, display relative `folder / file` names instead of full `/boot/home/...` paths in status bars, handle singular/plural counts (`1 note` vs `2 notes`), and expose an unobtrusive formatting bar for markup editors so shortcuts don't have to be memorized.

## 3. Icons, Resources (`.rdef`), BFS Attributes, MIME & 5-Locale Localization

- **HVIF Vector Icon & BFS Extended Attributes (Required for Tracker & Deskbar):**
  - Tracker and Deskbar read app icons from **BFS extended attributes** (`BEOS:ICON`, `BEOS:TYPE`, `BEOS:APP_SIG`, `BEOS:APP_FLAGS`, `BEOS:APP_VERSION`, `BEOS:FILE_TYPES`) inside the `.hpkg` archive — **not** from the ELF resource section alone (and `/boot/system/apps/*` is mounted read-only under `packagefs`, so Haiku cannot backfill attributes at runtime).
  - When generating HVIF polygons, always use `PATH_FLAG_CLOSED = 1<<1 (0x02)` and `PATH_FLAG_NO_CURVES = 1<<3 (0x08)` → **`0x0A`** for closed no-curve polygons (never `0x03`, which leaves `PATH_FLAG_NO_CURVES` unset and causes Haiku's `FlatIconImporter` to read 6 coords/point and fail!). Render and visually inspect the icon with Haiku's host `hvif2png` before shipping.
  - Embed resources AND write BFS extended attributes onto the staged binary via `scripts/embed-rdef.py --require-bfs-attrs` (which validates HVIF structure via `validate_hvif` and writes BFS attributes via `libroot_build.so`'s `fs_write_attr`, working identically in local cross-builds and GitHub Actions CI containers), verify with `scripts/embed-rdef.py --verify`, and assert in `scripts/build-hpkg.sh` that `"$PACKAGE_TOOL" list -a "$HPKG_PATH"` contains `<BEOS:ICON`, `<BEOS:APP_SIG`, and `<BEOS:TYPE`.
- **`app_flags` Choice:**
  - Document viewers/editors opened by Tracker double-click via `argv`: `B_MULTIPLE_LAUNCH | B_ARGV_ONLY`.
  - Single-instance utility/shell apps needing `BMessenger`/`hey` IPC: `B_SINGLE_LAUNCH` (without `B_ARGV_ONLY`).
- **MIME Associations (optional):** If the app opens file types, declare `file_types` in `.rdef` and ship a tiny C++ post-install helper calling `BMimeType::SetPreferredApp` from `boot/post-install/<pkg>_post_install.sh`.
- **5-Locale Catalogs:** Ship synchronized `.catkeys` catalogs for `en`, `de`, `es`, `fr`, `ja` under `data/catalogs/` -> installed to `data/locale/catalogs/<app-signature>/`. Sanitize locale overrides via `renku_kit::os_util::safe_locale_code`.

## 4. Security & Concurrency Checklist

- Store logs, caches, and temp files in a private `0o700` user directory (`user_home_dir("/boot/home").join("config/cache/<app>")`) opened via `renku_kit::os_util::{open_private_file_trunc, create_private_new_file, atomic_write_private}` (`libc::O_NOFOLLOW | libc::O_NONBLOCK`, `0o600`, `O_EXCL`). Never create predictable files in `/tmp`.
- **Cross-Process State Locking & Live Reload:** Whenever persistent state is shared across the GUI, Control Center widget, SpotLight plugin, or CLI, serialize read-modify-write via an advisory lock (`std::fs::File::lock()` on `<data_dir>/.<store>.lock`, `O_NOFOLLOW | O_CLOEXEC`, `0o600`), and reload on `(mtime, byte_len)` change in running GUIs before mutating or polling so external toggles (e.g. Pause/Lock) take effect immediately without being overwritten.
- Cap diagnostic log size (e.g. 256 KiB) and redact tokens/credentials before writing.
- Run all blocking I/O, image/PDF decoding, subprocess spawning, and network calls on `cx.background_executor()`, paired with a monotonic `u64` generation counter so stale results/windows are dropped cleanly.
- Strip control chars and Unicode BiDi overrides (`U+202A..=202E`, `U+2066..=2069`) from untrusted strings before rendering.
- Close child windows in `window.on_window_should_close` and tear down background workers in `Drop`.

## 5. Build, CI, Package & Verify Workflow

Run every step in order before committing or releasing:

1. **Host Tests, Clippy & Catalog Parity (exact CI match):**
   ```bash
   cargo test --locked --target x86_64-unknown-linux-gnu
   cargo clippy --locked --target x86_64-unknown-linux-gnu --all-targets -- -D warnings
   ```
   Verify all 5 `.catkeys` files have identical key lists and every `.rs` file has `SPDX-License-Identifier: MIT`.
2. **Cross-Compile THEN Package `.hpkg`:**
   ```bash
   HAIKU_SYSROOT=/home/ltouati/projects/haiku/haiku-nvmm/generated.x86_64/cross-tools-x86_64/sysroot \
     cargo build --locked -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku
   VERSION=0.1.<NEXT>~dev1 bash scripts/build-hpkg.sh
   ```
   *(Never run `build-hpkg.sh` without running `cargo build` first — it packages the prebuilt binary.)*
3. **Install, Interactive Live E2E & `/dont-make-me-think` Audit (Before `v0.1.0`):**
   - **Always use a `~dev<N>` prerelease suffix** for local pre-push test builds (`VERSION=<next-ci-version>~dev1`, `~dev2`, …; never bump plain release numbers ahead of CI tags). Haiku sorts `0.1.12~dev1 < 0.1.12~dev2 < 0.1.12`, so `package_daemon` cleanly remounts each iteration AND `renku-auto-update` / `pkgman` still upgrades automatically to the official CI release once pushed.
   - Install via `pkgman install -y /tmp/<pkg>.hpkg` (never `cp` over the same `.hpkg` filename or `package_daemon` won't remount the binary).
   - **Test real interactive workflows, not just launch screenshots:** drive cursor navigation (verifying zero text reflow), text selection + `Alt+C`/`Alt+V` clipboard round-trips (verified against Haiku `be_clipboard`), preview copy, and right-click context menus (opening and backdrop dismissal) across Light/EN and Dark/FR (`--dark --locale fr`), then visually inspect every screenshot before declaring done.
   - **Per-Feature E2E Gate:** For every new feature added (at `v0.1.0` and in every subsequent feature commit), add a dedicated E2E case in `tests/e2e/run-e2e.sh` (plus a headless GPUI click/keyboard interaction test) exercising the full user flow and asserting observable UI/disk/IPC persistence.
   - **Run `/dont-make-me-think` on every live E2E screenshot before releasing `v0.1.0`** to eliminate raw syntax leaks, clipped labels, hidden actions, and confusing paths upfront.
4. **Review, Commit, GitHub Repo, Full CI Release & Mandatory `renku-auto-update` Sync:**
   - Before committing/pushing any new C++/`libbe` FFI bridge, persistent file/network I/O, or major feature, run `/strict-code-reviewer` and `/security-reviewer` and add TDD regression tests for all Critical/High/Medium findings.
   - Commit with `subsystem: short imperative summary` (`<= 72` chars), `git commit -s`, and `Assisted-by: Antigravity`.
   - Ensure the repo exists under `ltouati/Renku<AppName>` with `.github/workflows/ci.yml` (all 4 jobs: `test-and-lint`, `package-renku-x86_64`, `qemu-e2e`, `publish-release`) and `tests/e2e/run-e2e.sh`, push `main`, and wait for CI to pass green and publish the `.hpkg` + `.sha256` GitHub Release.
   - **Sync `renku-auto-update` before considering the app shipped:** add the new repo to `COMPONENT_SPECS` (and `launch_roster restart` if it ships a daemon) in `ltouati/RenkuShell` (`packaging/renku-auto-update` + `tests/test_renku_auto_update.sh`), push/release `RenkuShell`, and verify `renku-auto-update --check --with-rsl` on hardware.
