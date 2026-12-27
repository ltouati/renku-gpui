// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use blade_graphics as gpu;

fn main() {
    println!("RenkuOS Phase 0B.1 blade-graphics Headless Smoke Test");

    // SAFETY: `gpu::Context::init` dynamically probes the system Vulkan ICD
    // in headless mode (`presentation: false`, no external window handles).
    let context = unsafe {
        gpu::Context::init(gpu::ContextDesc {
            presentation: false,
            validation: false,
            timing: false,
            capture: false,
            overlay: false,
            device_id: 0,
        })
    }
    .expect("blade-graphics Context::init failed");

    let info = context.device_information();
    println!(
        "  [PASS] blade-graphics initialized: {} ({})",
        info.device_name, info.driver_name
    );

    let buffer = context.create_buffer(gpu::BufferDesc {
        name: "renku-smoke-buf",
        size: 256,
        memory: gpu::Memory::Shared,
    });
    println!("  [PASS] allocated 256-byte shared GPU buffer");
    context.destroy_buffer(buffer);
}
