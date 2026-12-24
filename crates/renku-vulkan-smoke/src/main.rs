// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use ash::vk;
use std::ffi::CStr;

fn format_api_version(version: u32) -> String {
    format!(
        "{}.{}.{}",
        vk::api_version_major(version),
        vk::api_version_minor(version),
        vk::api_version_patch(version)
    )
}

fn probe_vulkan() -> Result<Vec<(String, String, bool)>, String> {
    let entry = unsafe { ash::Entry::load() }
        .map_err(|e| format!("failed to load libvulkan: {e}"))?;

    let app_info = vk::ApplicationInfo::default()
        .application_name(c"renku-vulkan-smoke")
        .application_version(vk::make_api_version(0, 0, 1, 0))
        .engine_name(c"renku-gpui")
        .engine_version(vk::make_api_version(0, 0, 1, 0))
        .api_version(vk::API_VERSION_1_2);

    let create_info = vk::InstanceCreateInfo::default().application_info(&app_info);
    let instance = unsafe { entry.create_instance(&create_info, None) }
        .map_err(|e| format!("vkCreateInstance failed: {e:?}"))?;

    let devices = unsafe { instance.enumerate_physical_devices() }
        .map_err(|e| format!("vkEnumeratePhysicalDevices failed: {e:?}"))?;

    let mut summary = Vec::with_capacity(devices.len());
    for pdev in devices {
        let props = unsafe { instance.get_physical_device_properties(pdev) };
        let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let api = format_api_version(props.api_version);

        let queues = unsafe { instance.get_physical_device_queue_family_properties(pdev) };
        let has_compute = queues
            .iter()
            .any(|q| q.queue_flags.contains(vk::QueueFlags::COMPUTE));
        summary.push((name, api, has_compute));
    }

    unsafe { instance.destroy_instance(None) };
    Ok(summary)
}

fn main() {
    println!("RenkuOS Phase 0B.1 Vulkan (ash) Headless Smoke Test");
    match probe_vulkan() {
        Ok(devices) => {
            println!("  Found {} Vulkan physical device(s):", devices.len());
            for (idx, (name, api, compute)) in devices.iter().enumerate() {
                println!(
                    "    [{idx}] {name} (Vulkan {api}, compute={compute})"
                );
            }
        }
        Err(err) => {
            eprintln!("  [ERROR] {err}");
            std::process::exit(1);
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
}
