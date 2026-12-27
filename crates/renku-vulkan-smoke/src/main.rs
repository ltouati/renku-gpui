// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Phase 0A.2 & 0B.1 RenkuOS Rust toolchain + Vulkan smoke test:
//! 1. Multi-threaded `std` (`std::thread`, `mpsc`, `Mutex`) + file locking (`flock`)
//! 2. C-FFI call into `libroot` (`getpid`)
//! 3. Dynamic `ash` Vulkan loader (`libvulkan.so` + physical device probe)

use ash::vk;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

unsafe extern "C" {
    fn getpid() -> i32;
}

fn format_api_version(version: u32) -> String {
    format!(
        "{}.{}.{}",
        vk::api_version_major(version),
        vk::api_version_minor(version),
        vk::api_version_patch(version)
    )
}

/// Verifies multi-threaded `std` scheduling, mutexes, and channels across 4 threads.
fn check_multithreaded_std() -> Result<u64, String> {
    let shared = Arc::new(Mutex::new(0u64));
    let (tx, rx) = mpsc::channel();
    let mut handles = Vec::with_capacity(4);

    for tid in 1u64..=4 {
        let shared_c = Arc::clone(&shared);
        let tx_c = tx.clone();
        handles.push(thread::spawn(move || {
            let subtotal: u64 = (1..=100).map(|i| i * tid).sum();
            *shared_c.lock().unwrap_or_else(|e| e.into_inner()) += subtotal;
            let _ = tx_c.send(subtotal);
        }));
    }
    drop(tx);

    for h in handles {
        h.join().map_err(|_| "worker thread panicked".to_string())?;
    }
    let chan_sum: u64 = rx.iter().sum();
    let mutex_sum = *shared.lock().unwrap_or_else(|e| e.into_inner());
    let expected: u64 = (1u64..=4).map(|tid| (1u64..=100).map(|i| i * tid).sum::<u64>()).sum();
    if chan_sum != expected || mutex_sum != expected {
        return Err(format!(
            "multithreaded sum mismatch: chan={chan_sum}, mutex={mutex_sum}, expected={expected}"
        ));
    }
    Ok(mutex_sum)
}

/// Verifies direct C-FFI linkage to POSIX/libroot (`getpid`).
fn check_c_ffi_pid() -> Result<i32, String> {
    // SAFETY: POSIX `getpid()` has no preconditions and always returns the current PID.
    let pid = unsafe { getpid() };
    if pid <= 0 {
        return Err(format!("invalid pid from C FFI getpid(): {pid}"));
    }
    Ok(pid)
}

/// RAII guard that removes a temporary test file on drop.
struct TempFileGuard(std::path::PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Verifies `std::fs::File::try_lock()` (Haiku `flock` patch in Rust 1.99+).
fn check_file_locking() -> Result<(), String> {
    let pid = check_c_ffi_pid()?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("renku_rust_flock_{pid}_{nanos}.tmp"));
    let file = std::fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| format!("failed to create lock test file: {e}"))?;
    let _guard = TempFileGuard(path);
    file.try_lock()
        .map_err(|e| format!("File::try_lock() failed: {e}"))?;
    file.unlock()
        .map_err(|e| format!("File::unlock() failed: {e}"))?;
    Ok(())
}

/// RAII guard ensuring `vkDestroyInstance` runs on all return paths.
struct InstanceGuard(ash::Instance);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` was created by `entry.create_instance` and no child
        // Vulkan objects (devices/surfaces) were created from it.
        unsafe { self.0.destroy_instance(None) };
    }
}

fn probe_vulkan() -> Result<Vec<(String, String, bool)>, String> {
    // SAFETY: Dynamically loads the system `libvulkan` shared library via `ash`.
    let entry = unsafe { ash::Entry::load() }
        .map_err(|e| format!("failed to load libvulkan: {e}"))?;

    let app_info = vk::ApplicationInfo::default()
        .application_name(c"renku-vulkan-smoke")
        .application_version(vk::make_api_version(0, 0, 1, 0))
        .engine_name(c"renku-gpui")
        .engine_version(vk::make_api_version(0, 0, 1, 0))
        .api_version(vk::API_VERSION_1_2);

    let create_info = vk::InstanceCreateInfo::default().application_info(&app_info);
    // SAFETY: `create_info` references stack-pinned `app_info` for the call duration.
    let instance = InstanceGuard(
        unsafe { entry.create_instance(&create_info, None) }
            .map_err(|e| format!("vkCreateInstance failed: {e:?}"))?,
    );

    // SAFETY: `instance.0` is a valid Vulkan instance kept alive by `InstanceGuard`.
    let devices = unsafe { instance.0.enumerate_physical_devices() }
        .map_err(|e| format!("vkEnumeratePhysicalDevices failed: {e:?}"))?;

    let mut summary = Vec::with_capacity(devices.len());
    for pdev in devices {
        // SAFETY: `pdev` was returned by `enumerate_physical_devices` on `instance.0`.
        let props = unsafe { instance.0.get_physical_device_properties(pdev) };
        let name = props
            .device_name_as_c_str()
            .map(|c| c.to_string_lossy().into_owned())
            .unwrap_or_else(|_| {
                let raw: Vec<u8> = props
                    .device_name
                    .iter()
                    .map(|&c| c as u8)
                    .take_while(|&b| b != 0)
                    .collect();
                String::from_utf8_lossy(&raw).into_owned()
            });
        let api = format_api_version(props.api_version);

        // SAFETY: `pdev` is a valid physical device handle belonging to `instance.0`.
        let queues = unsafe { instance.0.get_physical_device_queue_family_properties(pdev) };
        let has_compute = queues
            .iter()
            .any(|q| q.queue_flags.contains(vk::QueueFlags::COMPUTE));
        summary.push((name, api, has_compute));
    }

    Ok(summary)
}

fn main() {
    let require_vulkan = !std::env::args().any(|a| a == "--allow-no-vulkan");
    println!("RenkuOS Phase 0A.2 / 0B.1 Rust Toolchain + Vulkan Smoke Test");

    match check_multithreaded_std() {
        Ok(sum) => println!("  [PASS] Multi-threaded std (4 threads, Mutex + mpsc): sum={sum}"),
        Err(err) => {
            eprintln!("  [FAIL] Multi-threaded std: {err}");
            std::process::exit(1);
        }
    }

    match check_c_ffi_pid() {
        Ok(pid) => println!("  [PASS] C-FFI (libroot getpid): pid={pid}"),
        Err(err) => {
            eprintln!("  [FAIL] C-FFI: {err}");
            std::process::exit(1);
        }
    }

    match check_file_locking() {
        Ok(()) => println!("  [PASS] std::fs::File flock (try_lock/unlock)"),
        Err(err) => {
            eprintln!("  [FAIL] File locking: {err}");
            std::process::exit(1);
        }
    }

    match probe_vulkan() {
        Ok(devices) => {
            println!(
                "  [PASS] Vulkan (ash) loaded: {} physical device(s):",
                devices.len()
            );
            for (idx, (name, api, compute)) in devices.iter().enumerate() {
                println!("    [{idx}] {name} (Vulkan {api}, compute={compute})");
            }
        }
        Err(err) => {
            if require_vulkan {
                eprintln!("  [FAIL] Vulkan (ash): {err}");
                std::process::exit(1);
            } else {
                println!("  [SKIP] Vulkan (ash) not present on image (--allow-no-vulkan): {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_vulkan_version_correctly() {
        assert_eq!(format_api_version(vk::API_VERSION_1_2), "1.2.0");
        assert_eq!(format_api_version(vk::API_VERSION_1_3), "1.3.0");
    }

    #[test]
    fn multithreaded_std_c_ffi_and_flock_checks_pass() {
        assert_eq!(check_multithreaded_std().unwrap(), 50_500);
        assert!(check_c_ffi_pid().unwrap() > 0);
        check_file_locking().unwrap();
    }
}
