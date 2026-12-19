// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where a file lives: on a removable card or USB stick, or on a fixed disk.
//!
//! Files on removable media are copied into memory before they are read, so pulling the card
//! out mid-read gives an error instead of crashing Imai (see [`crate::ReadMode`]). The app also
//! uses [`is_removable`] to warn the user not to remove the card while an import runs.
//!
//! Detection is best effort and never fails: anything it cannot tell is treated as fixed.
//! Linux reads sysfs; Windows and macOS ask the system's disk list through `sysinfo`.

use std::path::Path;

/// True if `path` is on removable media (an SD or `CFexpress` card, a card reader, a USB stick).
///
/// Call it once per folder rather than once per file: on Windows and macOS it lists the
/// system's disks.
#[must_use]
pub fn is_removable(path: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    imp::is_removable(&path)
}

#[cfg(target_os = "linux")]
mod imp {
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    pub(super) fn is_removable(path: &Path) -> bool {
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        let dev = meta.dev();
        // glibc's major()/minor() encoding of dev_t.
        let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
        let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
        let Ok(sys) = std::fs::canonicalize(format!("/sys/dev/block/{major}:{minor}")) else {
            return false;
        };
        from_sysfs(&sys, |p| std::fs::read_to_string(p).ok())
    }

    /// Decides from the device's resolved sysfs path. A partition's `removable` flag lives on
    /// its parent disk. Card readers on USB and built-in SD slots (`mmcblk`) often report
    /// `removable = 0`, so the bus in the path counts too.
    pub(super) fn from_sysfs(sys: &Path, read: impl Fn(&Path) -> Option<String>) -> bool {
        let text = sys.to_string_lossy();
        if text.contains("/usb") || text.contains("/mmc") {
            return true;
        }
        let candidates: [PathBuf; 2] = [
            sys.join("removable"),
            sys.parent()
                .map_or_else(PathBuf::new, |p| p.join("removable")),
        ];
        candidates
            .iter()
            .any(|p| read(p).is_some_and(|s| s.trim() == "1"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn usb_and_sd_count_as_removable() {
            let none = |_: &Path| None;
            assert!(from_sysfs(
                Path::new("/sys/devices/pci0000:00/0000:00:14.0/usb2/2-1/host6/block/sdb/sdb1"),
                none
            ));
            assert!(from_sysfs(
                Path::new("/sys/devices/platform/mmc0/mmc_host/mmc0/block/mmcblk0/mmcblk0p1"),
                none
            ));
            assert!(!from_sysfs(
                Path::new("/sys/devices/pci0000:00/nvme/nvme0/nvme0n1/nvme0n1p2"),
                none
            ));
        }

        #[test]
        fn removable_flag_on_the_disk_counts_for_its_partitions() {
            let part = Path::new("/sys/devices/pci0000:00/ata1/host0/block/sdc/sdc1");
            let read = |p: &Path| {
                (p == Path::new("/sys/devices/pci0000:00/ata1/host0/block/sdc/removable"))
                    .then(|| "1\n".to_owned())
            };
            assert!(from_sysfs(part, read));
            assert!(!from_sysfs(part, |_| Some("0\n".to_owned())));
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use std::path::Path;

    use sysinfo::Disks;

    pub(super) fn is_removable(path: &Path) -> bool {
        let Ok(disks) = Disks::new_with_refreshed_list() else {
            return false;
        };
        // The disk whose mount point is the longest prefix of the path holds it.
        disks
            .iter()
            .filter(|d| path.starts_with(d.mount_point()))
            .max_by_key(|d| d.mount_point().as_os_str().len())
            .is_some_and(sysinfo::Disk::is_removable)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_path_is_not_removable() {
        assert!(!super::is_removable(std::path::Path::new(
            "/definitely/not/here.nef"
        )));
    }

    #[test]
    fn temp_dir_answers_without_panicking() {
        // CI's temp folder is on a fixed disk; the point is that detection runs cleanly.
        let dir = tempfile::tempdir().unwrap();
        let _ = super::is_removable(dir.path());
    }
}
