# renku-gpui

[![CI](https://github.com/ltouati/renku-gpui/actions/workflows/ci.yml/badge.svg)](https://github.com/ltouati/renku-gpui/actions/workflows/ci.yml)

Native Rust UI toolkit and GPU-accelerated windowing backend for building RenkuOS desktop applications with [GPUI](https://www.gpui.rs/).

## What It Provides

- **`gpui-renku` platform backend:** Full `gpui 0.3.0` `Platform`, `PlatformWindow`, `PlatformDisplay`, `PlatformDispatcher`, and `PlatformAtlas` implementation with Vulkan rendering via `blade-graphics` (over Reverse Venus or Lavapipe), software fallback, zero-copy `AS_SET_3D_OVERLAY` presentation, and event-driven **0 Hz idle sleep**.
- **`renku-kit` native widget kit:** Ready-made RenkuOS/Haiku controls (buttons, menus, menu bars, tabs, split views, lists, sliders, scrollbars, alerts, dialogs, and transitions) that automatically follow live RenkuOS Appearance settings, Light/Dark themes, and HiDPI font scaling.
- **`renku-window` OS bridge:** Thin C-ABI shim and safe Rust wrapper over Haiku `BApplication`, `BWindow`, `BBitmap`, overlays, and printing APIs.
- **Native text & password inputs (`CaretBlinkState` & `TextInputState::new_password`):** Jitter-free blinking text carets that disarm to **0 Hz** when unfocused, full selection/undo/redo/context-menu support, and hardened masked password fields (`TextInputState::new_password` + `renku_password_control`).
- **Fast pure-Rust image decoding (`fast_image`):** Reduced-IDCT JPEG decoding (`1/8`–`3/8`) with parallel `DRI`/`RST` band splitting and SIMD (`u32x4`) bilinear resizing for snappy wallpapers, thumbnails, and file previews.
- **Shared localization & formatting:** `detect_system_locale` (reading Haiku's binary `HMF1` `Locale settings` plus POSIX/BCP-47 variables) and single-pass `format_localized_single_pass` so apps automatically support English, French, German, Spanish, and Japanese without placeholder collision bugs.

## Apps Built on `renku-gpui` (16)

| Application | Purpose |
| :--- | :--- |
| [RenkuAirPrint](https://github.com/ltouati/RenkuAirPrint) | Driverless AirPrint & IPP Everywhere printing manager |
| [RenkuCalendar](https://github.com/ltouati/RenkuCalendar) | Native Calendar & Tasks suite with Google, iCloud & CalDAV sync |
| [RenkuCapture](https://github.com/ltouati/RenkuCapture) | Floating-HUD screenshot & screen recording tool |
| [RenkuCast](https://github.com/ltouati/RenkuCast) | AirPlay & Google Cast sender and receiver |
| [RenkuClipboard](https://github.com/ltouati/RenkuClipboard) | Clipboard history & reusable snippets manager |
| [RenkuConsole](https://github.com/ltouati/RenkuConsole) | Live system log viewer and console |
| [RenkuDeskbar](https://github.com/ltouati/RenkuDeskbar) | Pinned-app Deskbar with live window previews |
| [RenkuDrop](https://github.com/ltouati/RenkuDrop) | Zero-config LocalSend v2 LAN file & text sharing |
| [RenkuLockScreen](https://github.com/ltouati/RenkuLockScreen) | Native lock screen for RenkuOS |
| [RenkuMissionControl](https://github.com/ltouati/RenkuMissionControl) | Live window overview, workspace strip & snapping |
| [RenkuNotes](https://github.com/ltouati/RenkuNotes) | Markdown & BFS-indexed notes app |
| [RenkuPasswords](https://github.com/ltouati/RenkuPasswords) | KeePass KDBX 4 password, TOTP & SSH vault |
| [RenkuPreview](https://github.com/ltouati/RenkuPreview) | PDF & image viewer with markup tools |
| [RenkuQuickLook](https://github.com/ltouati/RenkuQuickLook) | Space-bar instant file previewer |
| [RenkuShell](https://github.com/ltouati/RenkuShell) | Control Center, Notification Center & Deskbar tray |
| [RenkuSpotLight](https://github.com/ltouati/RenkuSpotLight) | Unified keyboard launcher & quick search |

## Quick Start

Add the crates you need in your app's `Cargo.toml`:

```toml
[dependencies]
gpui = { version = "0.3.0", default-features = false }
gpui-renku = { git = "https://github.com/ltouati/renku-gpui", branch = "main" }
renku-kit = { git = "https://github.com/ltouati/renku-gpui", branch = "main" }
renku-window = { git = "https://github.com/ltouati/renku-gpui", branch = "main" }
```

Run the host test suite:

```bash
cargo test --target x86_64-unknown-linux-gnu --workspace
```

---

<details>
<summary><strong>Workspace Crates</strong></summary>

| Crate | Role |
| :--- | :--- |
| `crates/gpui-renku` | `gpui 0.3.0` platform, Vulkan `RenkuBladeRenderer`, software fallback, `RenkuTextSystem`, glyph atlas, and `PresentController`. |
| `crates/renku-kit` | `#![forbid(unsafe_code)]` Haiku/RenkuOS controls, `HaikuTheme`, `CaretBlinkState`, `TextInputState`, `fast_image`, animations, and safe `os_util` helpers. |
| `crates/renku-window` | C++ Haiku App/Interface Kit shim and safe Rust windowing/printing wrapper. |
| `crates/renku-kit-gallery` | Interactive widget gallery & live Appearance verification app. |
| `crates/renku-gpui-demo` | Minimal GPUI counter & text rendering demo app. |
| `crates/renku-blade-window` | Standalone `blade-graphics` fullscreen shader window test. |
| `crates/renku-blade-smoke` | Headless `blade-graphics` Vulkan initialization check. |
| `crates/renku-vulkan-smoke` | Headless `ash` Vulkan loader & device probe. |

</details>

<details>
<summary><strong>Building, Testing &amp; QEMU E2E</strong></summary>

```bash
# 1. Host unit & headless GPUI tests + Clippy
cargo test --target x86_64-unknown-linux-gnu --workspace
cargo clippy --target x86_64-unknown-linux-gnu --workspace --all-targets -- -D warnings

# 2. Cross-compile for RenkuOS (x86_64-unknown-haiku)
scripts/setup-sysroot.sh
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku -p renku-gpui-demo
```

- `scripts/run-qemu-e2e.sh` — Boots a live RenkuOS QEMU image to verify rendering, widget parity, and E2E behavior.
- `packaging/rust_bin-1.99.0.recipe` — Draft `RenkuOSPorts` recipe for native Rust on RenkuOS.

</details>

<details>
<summary><strong>Architecture &amp; Safety</strong></summary>

- **Safe UI Layer:** `renku-kit` enforces `#![forbid(unsafe_code)]`, isolating all Haiku C++ FFI inside `renku-window` and Vulkan interop inside `gpui-renku`.
- **Defensive OS Helpers (`renku_kit::os_util`):** Provides `safe_locale_code`, `detect_system_locale`, `format_localized_single_pass`, `O_NOFOLLOW | O_NONBLOCK` bounded file reads, and symlink-safe atomic `0600` private writes.
- **Zero-Idle Event Loop:** Platform event dispatch and `CaretBlinkState` wake only on input, animations, or active timers—consuming 0 Hz CPU/GPU when windows are idle.

</details>

## License

MIT — see [LICENSE](LICENSE).
