// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=cpp/renku_window_shim.h");
    println!("cargo:rerun-if-changed=cpp/reveal_policy.h");
    println!("cargo:rerun-if-changed=cpp/renku_window_shim.cpp");
    println!("cargo:rerun-if-changed=cpp/renku_kit_bridge.cpp");
    println!("cargo:rerun-if-changed=cpp/renku_print_bridge.cpp");
    println!("cargo:rerun-if-env-changed=RENKU_CROSS_TOOLS");
    println!("cargo:rerun-if-env-changed=HAIKU_SYSROOT");
    println!("cargo:rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "haiku" {
        return;
    }

    let sysroot_from_rustflags = || -> Option<String> {
        let flags = env::var("CARGO_ENCODED_RUSTFLAGS").ok()?;
        for part in flags.split('\x1f') {
            if let Some(sr) = part.strip_prefix("link-arg=--sysroot=")
                && !sr.is_empty()
            {
                return Some(sr.to_string());
            }
            if let Some(sr) = part.strip_prefix("--sysroot=")
                && !sr.is_empty()
            {
                return Some(sr.to_string());
            }
        }
        None
    };

    let sysroot_env = env::var("HAIKU_SYSROOT")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(sysroot_from_rustflags);

    let cross_root = env::var("RENKU_CROSS_TOOLS")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            sysroot_env.as_deref().and_then(|s| {
                std::path::Path::new(s)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
            })
        })
        .or_else(|| {
            for var in ["CARGO_MANIFEST_DIR", "OUT_DIR"] {
                if let Ok(base) = env::var(var) {
                    for anc in std::path::Path::new(&base).ancestors() {
                        let cand = anc.join("haiku-nvmm/generated.x86_64/cross-tools-x86_64");
                        if cand.is_dir() {
                            return Some(cand.to_string_lossy().into_owned());
                        }
                    }
                }
            }
            None
        })
        .expect("set RENKU_CROSS_TOOLS or HAIKU_SYSROOT when targeting Haiku");
    let sysroot = sysroot_env.unwrap_or_else(|| format!("{cross_root}/sysroot"));
    let headers = format!("{sysroot}/boot/system/develop/headers");
    let gxx = format!("{cross_root}/bin/x86_64-unknown-haiku-g++");

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .compiler(&gxx)
        .file("cpp/renku_window_shim.cpp")
        .file("cpp/renku_kit_bridge.cpp")
        .file("cpp/renku_print_bridge.cpp")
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
