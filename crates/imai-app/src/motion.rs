// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether the operating system asks for reduced motion.
//!
//! Called once at start-up, before the window exists, so the small registry read or process
//! call never runs on the UI thread.
//!
//! - `IMAI_REDUCED_MOTION=1` or `0` overrides the OS.
//! - Windows: "Animation effects" off (Settings > Accessibility > Visual effects) also turns off
//!   `HKCU\Control Panel\Desktop\WindowMetrics\MinAnimate`, which is what we read.
//! - macOS: System Settings > Accessibility > Display > Reduce motion
//!   (`defaults read com.apple.universalaccess reduceMotion`).
//! - Linux and other Unix desktops: GNOME's `org.gnome.desktop.interface enable-animations`
//!   via `gsettings`, if present.

/// True when animations should be turned off.
pub fn prefers_reduced_motion() -> bool {
    if let Ok(v) = std::env::var("IMAI_REDUCED_MOTION") {
        return matches!(v.trim(), "1" | "true" | "yes");
    }
    let reduced = os_prefers_reduced_motion();
    tracing::info!(reduced, "reduced motion");
    reduced
}

#[cfg(windows)]
fn os_prefers_reduced_motion() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Control Panel\Desktop\WindowMetrics")
        .and_then(|k| k.get_value::<String, _>("MinAnimate"))
        .is_ok_and(|v| v.trim() == "0")
}

#[cfg(target_os = "macos")]
fn os_prefers_reduced_motion() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "1")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn os_prefers_reduced_motion() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "false")
}

#[cfg(not(any(windows, unix)))]
fn os_prefers_reduced_motion() -> bool {
    false
}
