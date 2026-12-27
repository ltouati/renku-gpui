// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=cpp/renku_window_shim.h");
    println!("cargo:rerun-if-changed=cpp/renku_window_shim.cpp");
    println!("cargo:rerun-if-changed=cpp/renku_kit_bridge.cpp");
    println!("cargo:rerun-if-env-changed=RENKU_CROSS_TOOLS");
    println!("cargo:rerun-if-env-changed=HAIKU_SYSROOT");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "haiku" {
        return;
    }

    let cross_root = env::var("RENKU_CROSS_TOOLS")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            env::var("HAIKU_SYSROOT")
                .ok()
                .filter(|s| !s.is_empty())
                .and_then(|s| {
                    std::path::Path::new(&s)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                })
        })
        .or_else(|| {
            let manifest = std::path::PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
            let sibling = manifest.join("../../../haiku-nvmm/generated.x86_64/cross-tools-x86_64");
            sibling.is_dir().then(|| sibling.to_string_lossy().into_owned())
        })
        .expect("set RENKU_CROSS_TOOLS or HAIKU_SYSROOT when targeting Haiku");
    let sysroot = env::var("HAIKU_SYSROOT")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{cross_root}/sysroot"));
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
