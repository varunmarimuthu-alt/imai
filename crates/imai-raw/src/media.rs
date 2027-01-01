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

/// `\\?\E:\DCIM` as `E:\DCIM`. Windows gives the first form for a path made canonical, and the
/// second for its drives; to Rust, one is never inside the other.
#[cfg(any(test, not(target_os = "linux")))]
fn without_verbatim(path: &Path) -> &Path {
    let plain = path.to_str().and_then(|p| p.strip_prefix(r"\\?\"));
    plain
        .filter(|p| p.as_bytes().get(1) == Some(&b':'))
        .map_or(path, Path::new)
}

/// The folder every camera makes on a card (the DCF standard).
const CAMERA: &str = "DCIM";

/// True if `path` is on a camera's card: a removable volume with a `DCIM` folder. Some readers for
/// fast cards show them as fixed drives, so there a drive's own top folder and what is in its
/// `DCIM` count too; other folders of a fixed drive never do.
///
/// It asks the system, so not on a UI thread.
#[must_use]
pub fn is_camera_card(path: &Path) -> bool {
    camera_card(path, is_removable)
}

/// The top of the card that `path` is on: the highest folder with a `DCIM`, or `path` itself if
/// there is none.
#[must_use]
pub fn top_of_card(path: &Path) -> &Path {
    path.ancestors()
        .filter(|a| !a.as_os_str().is_empty() && a.join(CAMERA).is_dir())
        .last()
        .unwrap_or(path)
}

fn camera_card(path: &Path, removable: impl Fn(&Path) -> bool) -> bool {
    path.ancestors()
        .filter(|a| !a.as_os_str().is_empty() && a.join(CAMERA).is_dir())
        .any(|a| {
            let inside = path
                .strip_prefix(a)
                .ok()
                .and_then(|r| r.components().next());
            let own = inside.is_none_or(|c| c.as_os_str().eq_ignore_ascii_case(CAMERA));
            (a.parent().is_none() && own) || removable(a)
        })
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
        let path = super::without_verbatim(path);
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

    #[test]
    fn a_canonical_windows_path_is_found_on_its_drive() {
        use std::path::Path;
        for (from, to) in [
            (r"\\?\E:\DCIM\100NZ8__", r"E:\DCIM\100NZ8__"),
            (r"E:\DCIM", r"E:\DCIM"),
            (r"\\?\UNC\nas\photos", r"\\?\UNC\nas\photos"),
            ("/media/card", "/media/card"),
        ] {
            assert_eq!(super::without_verbatim(Path::new(from)), Path::new(to));
        }
    }

    #[test]
    fn the_top_of_a_card_is_found_from_within() {
        let t = tempfile::tempdir().unwrap();
        let card = t.path().join("card");
        let folder = card.join("DCIM/100NZ8__");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(super::top_of_card(&folder), card);
        assert_eq!(super::top_of_card(&card), card);
        assert_eq!(super::top_of_card(t.path()), t.path());
    }

    #[test]
    fn a_camera_s_card_is_told_from_other_places() {
        use super::camera_card;
        let t = tempfile::tempdir().unwrap();
        let folder = t.path().join("card/DCIM/100NZ8__");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(t.path().join("card/PRIVATE")).unwrap();
        std::fs::create_dir_all(t.path().join("stick/Kabini")).unwrap();
        for p in ["card", "card/DCIM", "card/DCIM/100NZ8__", "card/PRIVATE"] {
            assert!(camera_card(&t.path().join(p), |_| true), "{p}");
            // A copy of a card in a folder of a fixed drive is a folder like any other.
            assert!(!camera_card(&t.path().join(p), |_| false), "{p}");
        }
        // A stick or an external drive with photos, but not from a camera.
        assert!(!camera_card(&t.path().join("stick/Kabini"), |_| true));
    }
}
