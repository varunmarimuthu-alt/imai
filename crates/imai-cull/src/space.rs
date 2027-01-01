// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether everything fits before anything is copied: half a backup is easily taken for a whole
//! one.

use std::path::Path;

use crate::writer::CullError;

/// How much room is free on the drive a folder is on, in bytes; `None` if it will not say. A plan
/// carries it, so that tests can have a full drive.
pub type Free = fn(&Path) -> Option<u64>;

/// The room left for this user on the drive of `dir`, which must exist.
pub fn free(dir: &Path) -> Option<u64> {
    match fs4::available_space(dir) {
        Ok(n) => Some(n),
        Err(e) => {
            tracing::warn!(op = "free_space", error = %e);
            None
        }
    }
}

/// A file takes up whole blocks; the largest usual ones on big drives and cards.
const BLOCK: u64 = 128 << 10;
/// Left over for the list of checksums, and for the system.
const SPARE: u64 = 64 << 20;

/// The room a file of `bytes` takes up.
pub(crate) fn takes(bytes: u64) -> u64 {
    bytes.div_ceil(BLOCK).saturating_mul(BLOCK)
}

/// Refuses to start if `need` bytes do not fit into `dir`, or if that cannot be known.
pub(crate) fn must_fit(dir: &Path, need: u64, free: Free, what: &str) -> Result<(), String> {
    if need == 0 {
        return Ok(());
    }
    let Some(free) = free(dir) else {
        return Err(format!(
            "the drive for {what} does not say how much room it has. Nothing was copied"
        ));
    };
    let need = need.saturating_add(SPARE);
    if need > free {
        return Err(format!(
            "there is not enough room for {what}: it needs {}, and {} is free. Nothing was copied",
            in_words(need),
            in_words(free)
        ));
    }
    Ok(())
}

/// `12.3 GB`, as Windows and drive makers write sizes in everyday use.
fn in_words(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)] // for display
    let mb = bytes as f64 / 1e6;
    if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1000.0)
    }
}

/// Whether a copy failed because the drive is full.
pub(crate) fn is_full(e: &CullError) -> bool {
    use std::io::ErrorKind::{QuotaExceeded, StorageFull};
    matches!(e, CullError::Io { source, .. } if matches!(source.kind(), StorageFull | QuotaExceeded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_fit_or_cannot_be_known_is_refused() {
        let here = Path::new(".");
        assert!(free(here).is_some());
        let gb = 1_000_000_000;
        assert!(must_fit(here, gb, |_| Some(2_000_000_000), "x").is_ok());
        let no = must_fit(here, 2 * gb, |_| Some(2_000_000_000), "the backup").unwrap_err();
        assert!(no.contains("2.1 GB") && no.contains("2.0 GB"), "{no}");
        assert!(must_fit(here, 1, |_| None, "x").is_err());
        // Nothing to copy needs no room.
        assert!(must_fit(here, 0, |_| Some(0), "x").is_ok());
        assert_eq!((takes(0), takes(1), takes(131_073)), (0, 131_072, 262_144));
    }
}
