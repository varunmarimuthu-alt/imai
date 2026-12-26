// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reviewed helper for imai-id's only writes, listed in SECURITY.md: Imai's own model
//! folder and its GBIF cache. Names are Imai-built ASCII; each file is written to a temporary
//! name, `fsync`ed and renamed into place, so a crash leaves the old file or none.

use std::io::Write;
use std::path::Path;

use crate::IdError;

/// An Imai-built name: ASCII letters, digits, `._-+`, not starting with a dot.
pub fn is_own_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.len() <= 120
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
}

/// Writes `bytes` to `dir/name` (creating `dir`), atomically.
///
/// # Errors
/// If the name is not an Imai-built name, or the write fails.
pub fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), IdError> {
    if !is_own_name(name) {
        return Err(IdError::Pack(format!("refusing to write {name:?}")));
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".imai-tmp-{name}"));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dir.join(name))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(result?)
}

/// Writes a file streamed from `fill`, kept only if `fill` succeeds (it checks what it wrote,
/// e.g. a checksum, before returning); otherwise nothing is left behind.
///
/// # Errors
/// If the name is not Imai-built, the write fails, or `fill` refuses.
pub fn write_streamed(
    dir: &Path,
    name: &str,
    fill: &mut dyn FnMut(&mut dyn Write) -> Result<(), IdError>,
) -> Result<(), IdError> {
    if !is_own_name(name) {
        return Err(IdError::Pack(format!("refusing to write {name:?}")));
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".imai-tmp-{name}"));
    let result = (|| {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        fill(&mut f)?;
        let f = f.into_inner().map_err(|e| IdError::Io(e.into_error()))?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dir.join(name))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn writes_only_own_names_and_leaves_no_temporaries() {
        let d = tempfile::tempdir().unwrap();
        write_atomic(d.path(), "gbif_birds_+10.3_+77.0_100.json", b"{}").unwrap();
        assert_eq!(
            std::fs::read(d.path().join("gbif_birds_+10.3_+77.0_100.json")).unwrap(),
            b"{}"
        );
        for bad in ["../x", "a/b", ".x", "", "naïve"] {
            assert!(write_atomic(d.path(), bad, b"x").is_err(), "{bad}");
        }
        let refused = write_streamed(d.path(), "m.onnx", &mut |w| {
            w.write_all(b"abc")?;
            Err(IdError::Pack("checksum".into()))
        });
        assert!(refused.is_err());
        let names: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }
}
