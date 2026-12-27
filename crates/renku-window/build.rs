// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=cpp/renku_window_shim.h");
    println!("cargo:rerun-if-changed=cpp/renku_window_shim.cpp");
    println!("cargo:rerun-if-changed=cpp/renku_kit_bridge.cpp");
    println!("cargo:rerun-if-env-changed=RENKU_CROSS_TOOLS");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "haiku" {
        return;
    }

    let cross_root = env::var("RENKU_CROSS_TOOLS").unwrap_or_else(|_| {
        "/home/ltouati/projects/haiku/haiku-nvmm/generated.x86_64/cross-tools-x86_64".to_string()
    });
    let sysroot = format!("{cross_root}/sysroot");
    let headers = format!("{sysroot}/boot/system/develop/headers");
    let gxx = format!("{cross_root}/bin/x86_64-unknown-haiku-g++");

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .compiler(&gxx)
        .file("cpp/renku_window_shim.cpp")
        .file("cpp/renku_kit_bridge.cpp")
        .include("cpp")
        .include(&headers)
        .include(format!("{headers}/os"))
        .include(format!("{headers}/os/app"))
        .include(format!("{headers}/os/interface"))
        .include(format!("{headers}/os/storage"))
        .include(format!("{headers}/os/support"))
        .include(format!("{headers}/os/kernel"))
        .include(format!("{headers}/posix"))
        .include(format!("{headers}/config"))
        .flag(format!("--sysroot={sysroot}"))
        .flag("-std=c++17")
        .flag("-O2")
        .flag("-Wall")
        .flag("-Wextra")
        .cpp_link_stdlib("stdc++")
        .compile("renku_window_shim");

    println!("cargo:rustc-link-lib=dylib=be");
    println!("cargo:rustc-link-lib=dylib=root");
}
