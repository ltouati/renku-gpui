# RenkuOS GPUI Pitfalls & Live Hardware E2E Reference

## Common Pitfalls & Exact Fixes

| Symptom | Root Cause | Fix |
| --- | --- | --- |
| Rebuilt app behaves identically after `scp` to `/boot/system/packages/` | Overwrote the same `.hpkg` filename via `cp`; Haiku `package_daemon` skips remounting unchanged version filenames | Bump a `~dev<N>` prerelease suffix (`VERSION=<next-ci-ver>~dev1`, `~dev2`, …) and install via `pkgman install -y /tmp/<pkg>.hpkg` — sorts below the final CI release so `renku-auto-update` still upgrades cleanly |
| Packaging succeeds with stale code | `scripts/build-hpkg.sh` packages existing `target/x86_64-unknown-haiku/release/<bin>` without invoking Cargo | Always run `HAIKU_SYSROOT=... cargo build --locked -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku` first |
| Window opens clipped off right/bottom of 1024×768 screen | Hardcoded `1120×740 * ui_scale` or `1920×1080` fallback bounds | Query `cx.primary_display()` (backed by `renku_window::query_desktop_layout()`) and clamp `win_w`/`win_h` to display bounds minus titlebar & Deskbar |
| Tofu boxes (`▯`) in menu checkmarks or shortcut arrows | Haiku Noto Sans lacks `✓` (U+2713) and `←`/`→` (U+2190/2192) | Use `renku-kit` `AaCanvas` vector sprites for checkmarks/arrows and ASCII shortcut strings (`Left`, `Right`) |
| Dropdown menus paint behind canvas or don't close on outside click | Plain `absolute()` child inside top bar paints before sibling canvas | Use `renku_menu_bar_interactive` (deferred priority-20 popup with `.occlude()`) + `renku_menu_bar_backdrop` as last child of root `.relative()` container |
| Keyboard typing / shortcuts don't work in modals or main view | Root view does not implement `Focusable` or lost focus on re-render | Implement `Focusable`, call `window.focus(&self.focus_handle, cx)` in `render()`, and handle `key_char` + `key` + `numpad0..9` |
| Disabled buttons or subtitles become unreadable in Dark mode | Used `tint_color(col, factor)` which brightens/darkens in one fixed direction | Use `renku_kit::theme::lerp_color(fg, bg, t)` for theme-symmetric muting |
| GPU memory grows or image freezes after 1 frame | Replaced `RenderImage` without releasing prior GPU atlas tile | Call `window.drop_image(prev)` + `window.refresh()` whenever replacing a live `RenderImage` |
| Panic `Option::unwrap() on None` inside `gpui::Window::current_view` when starting an animation | Called `window.request_animation_frame()` inside an `on_click` / `on_key_down` event handler instead of `render()` | Never call `window.request_animation_frame()` in event handlers; call `cx.notify()` and let `Animated::sample(window, cx)` request frames during `render()` |
| `killall` misses running app or `awk '{print $2}'` returns path fragment | Haiku `ps` shows `/boot/system/apps/<App> <args with spaces>` before PID column | Parse numeric PID from the right: `ps \| awk '/\/boot\/system\/apps\/<App>/ && !/awk/ {print $(NF-3)}'` |
| Local `cargo clippy` passes but GitHub CI fails | CI runs `cargo clippy --locked --all-targets -- -D warnings` (includes `#[cfg(test)]`) | Always run with `--locked --all-targets -- -D warnings` locally |
| `package create` fails with `License 'MIT' isn't contained in package!` or `lib:libbe` activation error | Missing `data/licenses/MIT` in staging dir or listing `lib:libbe` in `.PackageInfo` | Copy `LICENSE` to `data/licenses/MIT` and require only `haiku` (never `lib:libbe`) |
| Heap over-read or crash unmarshalling saved `BMessage` settings (`BPrintJob`, etc.) | Called unbounded `BMessage::Unflatten(const char*)` on a byte buffer | Wrap bytes in `BMemoryIO(buf, len)` and call `msg.Unflatten(&io)` with explicit size limits |
| Crash/UAF during app exit while a print/file dialog runs on a worker thread | C++ FFI worker touched `be_app` after main-thread teardown started | Retain `be_app` across worker calls (`renku_app_try_retain()` / `renku_app_release()`) and abort via `Arc<AtomicBool>` on window close |
| Rotated/flipped image or PDF redactions/annotations burn into the wrong spot | Stored or burned annotations in post-transform view coordinates | Store markup in canonical source-page coordinates (`source_to_view_rect` / `view_to_source_rect`) and burn redactions in source space *before* flip/rotate (test all 16 dihedral orientations) |
| Rust compile error (`reached recursion limit`) or clipped `ja` menu items in cascading submenus | Generic recursive `render_popup_menu<F>` monomorphization or ASCII-only width estimate | Factor a non-generic `render_popup_menu_impl` taking `Rc<dyn Fn(...)>` and weight CJK glyphs in `menu_dropdown_width` |

## Live Hardware E2E Testing Recipe (Haiku / `shredder`)

1. **Screenshots:**
   Use Haiku's native CLI: `screenshot -s -w -b /tmp/e2e_step.png` (captures active window with border cleanly, or omit `-w` for full desktop).
2. **Reliable Input Injection (`BApplication` + `BMessenger`):**
   - Haiku requires the injector process to instantiate a `BApplication` before `BMessenger::SendMessage` can resolve scripting replies.
   - Query `Messenger` of `View 0` of `Window 0` on the target signature (`application/x-vnd.RenkuOS-<App>`), then send `B_MOUSE_MOVED`, `B_MOUSE_DOWN`, `B_MOUSE_UP` (with `be:view_where`, `where`, `screen_where`, `B_PRIMARY_MOUSE_BUTTON`), and `B_KEY_DOWN` (`bytes`, `byte`, `raw_char`, `key`, `modifiers`).
   - **Note on `B_ARGV_ONLY`:** If the packaged `.rdef` sets `B_ARGV_ONLY` (so Tracker double-clicks pass `argv[1]`), `be_roster` blocks `BMessenger` to that packaged binary. For automated click/key E2E, verify launch + rendering on `/boot/system/apps/<App>` first, then run the interactive `BMessenger` drive against the identical un-rdef'd release binary (`/tmp/renku-<app>`), and clean up all `/tmp` test binaries afterward.
3. **Visual Inspection Matrix:**
   Always inspect screenshots directly across:
   - Default Light theme (1024×768 / 1x)
   - Dark theme + non-English locale (`--dark --locale fr`) to catch contrast inversions and text truncation
   - Multi-document / active-tool / modal error states
   - Mid-animation + settled states for interactive transitions
