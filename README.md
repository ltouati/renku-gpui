# renku-gpui

Reusable **GPUI (`gpui.rs`)** platform backend and windowing library for **RenkuOS** (and Haiku-compatible systems), powered by **`blade-graphics` (Vulkan)** over **Reverse Venus** (or Mesa Lavapipe fallback).

## Workspace Crates

| Crate | Purpose |
| :--- | :--- |
| `crates/gpui-renku` | `gpui 0.3.0` `Platform`, `PlatformWindow`, `PlatformDisplay`, `PlatformDispatcher`, `PlatformAtlas` (`1024×1024` `R8Unorm` shelf-packed glyph atlas), `RenkuTextSystem` (`fontdue` + RenkuOS `Noto Sans`), `PresentController` (`AS_SET_3D_OVERLAY` zero-copy underlay + direct fallback), and `RenkuBladeRenderer` (WGSL Rounded-Quad + Monochrome Glyph pipelines). |
| `crates/renku-window` | Thin C-ABI `BApplication`/`BWindow`/`BBitmap` + `AS_SET_3D_OVERLAY` shim and safe Rust wrapper. |
| `crates/renku-gpui-demo` | Interactive GPUI (`div().flex()...`) demo application with clickable state and GPU-rendered `Noto Sans` text. |
| `crates/renku-blade-window` | Standalone `blade-graphics` WGSL fullscreen shader window demo. |
| `crates/renku-blade-smoke` | Headless `blade-graphics` Vulkan initialization smoke test. |
| `crates/renku-vulkan-smoke` | Headless `ash` Vulkan loader & physical device probe. |

## Scripts & Packaging

- `scripts/setup-sysroot.sh` — Assembles a symlinked `x86_64-unknown-haiku` sysroot from a `RenkuOS/Source` `generated.x86_64` build tree.
- `packaging/rust_bin-1.99.0.recipe` — Draft `RenkuOS/RenkuOSPorts` recipe for native Rust 1.99.0 on RenkuOS (with `LIBRARY_PATH` cargo wrapper).

## Building & Testing

```bash
# 1. Run host TDD unit tests
cargo test --target x86_64-unknown-linux-gnu --workspace

# 2. Cross-compile for RenkuOS (x86_64-unknown-haiku)
scripts/setup-sysroot.sh
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku -p renku-gpui-demo
```

## Using `gpui-renku` in Standalone RenkuOS Apps

```toml
[dependencies]
gpui = { version = "0.3.0", default-features = false }
gpui-renku = { git = "https://github.com/ltouati/renku-gpui" }
```

## License

MIT — see [LICENSE](LICENSE).
