// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The network: GBIF records near a place, (re)downloading model packs from Imai's GitHub
//! releases, and the list of those. Listed in SECURITY.md. HTTPS only, to three fixed hosts, with the system's
//! certificate store; nothing about the user or their photos is sent except, for GBIF, a
//! point rounded to 0.1° (about 11 km) and the group's taxon.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::IdError;
use crate::lists::{Fetch, GBIF_SEARCH};
use crate::pack::{FileEntry, Group, MANIFEST, Manifest, RELEASE_BASE};

/// The only URLs fetched.
fn allowed(url: &str) -> bool {
    url.starts_with(&format!("{GBIF_SEARCH}?"))
        || url.starts_with(RELEASE_BASE)
        || url == crate::updates::RELEASES
}

/// HTTPS through `ureq`.
pub struct Https {
    agent: ureq::Agent,
}

/// HTTPS only, with the system's certificates; nothing that redirects is followed off HTTPS.
/// `answer`: how long a host may take to start answering.
pub(crate) fn agent(answer: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .https_only(true)
        .tls_config(tls)
        // No overall limit: a large model over a slow line may take a long time. A host that
        // does not connect or answer is given up on.
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(answer))
        .user_agent("Imai (github.com/varunmarimuthu-alt/imai)")
        .build()
        .new_agent()
}

impl Default for Https {
    fn default() -> Self {
        Self {
            agent: agent(Duration::from_mins(1)),
        }
    }
}

fn net(e: impl std::fmt::Display) -> IdError {
    IdError::Network(e.to_string())
}

impl Https {
    fn reader(&self, url: &str) -> Result<impl Read, IdError> {
        if !allowed(url) {
            return Err(IdError::Network(format!("refusing to fetch {url}")));
        }
        let r = self.agent.get(url).call().map_err(net)?;
        Ok(r.into_body().into_reader())
    }
}

impl Fetch for Https {
    fn get(&self, url: &str) -> Result<Vec<u8>, IdError> {
        let mut out = Vec::new();
        self.reader(url)?
            .take(8 << 20)
            .read_to_end(&mut out)
            .map_err(net)?;
        Ok(out)
    }
}

/// Progress: bytes done, bytes in all, the file.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64, &str);

/// Fetches files into `dir`, each checked against its SHA-256 before it replaces anything.
/// Files already present and whole are kept.
///
/// # Errors
/// If a file cannot be fetched or fails its checksum (nothing of it is kept).
pub fn fetch_files(
    https: &Https,
    dir: &Path,
    manifest: &Manifest,
    files: &[(String, FileEntry)],
    progress: Progress<'_>,
) -> Result<(), IdError> {
    let total: u64 = files.iter().map(|f| f.1.bytes).sum();
    let mut done = 0;
    for (name, entry) in files {
        let target = dir.join(name);
        if std::fs::metadata(&target).map(|m| m.len()).ok() == Some(entry.bytes)
            && crate::pack::sha256_file(&target).ok().as_deref() == Some(entry.sha256.as_str())
        {
            done += entry.bytes;
            progress(done, total, name);
            continue;
        }
        let url = manifest.url(name);
        let base = done;
        crate::own_files::write_streamed(dir, name, &mut |w| {
            let mut r = https.reader(&url)?;
            let mut hash = Sha256::new();
            let mut got = 0u64;
            let mut buf = vec![0u8; 1 << 20];
            loop {
                let k = r.read(&mut buf).map_err(net)?;
                if k == 0 {
                    break;
                }
                got += k as u64;
                if got > entry.bytes {
                    return Err(IdError::Network(format!(
                        "{name} is larger than the manifest says"
                    )));
                }
                hash.update(&buf[..k]);
                w.write_all(&buf[..k])?;
                progress(base + got, total, name);
            }
            let h = crate::pack::hex(&hash.finalize());
            if got == entry.bytes && h == entry.sha256 {
                Ok(())
            } else {
                Err(IdError::Pack(format!(
                    "{name} failed its checksum; nothing was kept"
                )))
            }
        })?;
        done += entry.bytes;
    }
    Ok(())
}

/// Installs or repairs a pack in `dir`: the shared part, the router and `groups`, then the
/// manifest last, so a pack is usable only when complete.
///
/// # Errors
/// If the manifest or a file cannot be fetched or checked.
pub fn install(
    https: &Https,
    dir: &Path,
    version: &str,
    groups: &[Group],
    progress: Progress<'_>,
) -> Result<Manifest, IdError> {
    if !crate::pack::is_release_tag(version) {
        return Err(IdError::Pack(format!("{version:?} is not a release tag")));
    }
    let url = format!("{RELEASE_BASE}{version}/{MANIFEST}");
    let raw = https.get(&url)?;
    let text = String::from_utf8(raw).map_err(|_| IdError::Pack("manifest is not UTF-8".into()))?;
    let manifest = Manifest::parse(&text)?;
    if manifest.version != version {
        return Err(IdError::Pack(format!(
            "the {version} release holds a {} manifest",
            manifest.version
        )));
    }
    let mut files: Vec<(String, FileEntry)> = manifest.shared_files.clone().into_iter().collect();
    if let Some(r) = &manifest.router {
        files.extend(r.files.clone());
    }
    for g in groups {
        let spec = manifest
            .group(*g)
            .ok_or_else(|| IdError::Pack(format!("{version} has no {g} pack")))?;
        files.extend(spec.files.clone());
    }
    fetch_files(https, dir, &manifest, &files, progress)?;
    crate::own_files::write_atomic(dir, MANIFEST, text.as_bytes())?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gbif_and_imai_releases() {
        assert!(allowed(
            "https://api.gbif.org/v1/occurrence/search?taxonKey=212"
        ));
        assert!(allowed(
            "https://github.com/varunmarimuthu-alt/imai/releases/download/models-v3/x.npy"
        ));
        assert!(!allowed(
            "https://api.gbif.org.evil.example/v1/occurrence/search?x"
        ));
        assert!(!allowed("http://api.gbif.org/v1/occurrence/search?x"));
        assert!(!allowed(
            "https://github.com/someone/else/releases/download/x"
        ));
    }
}
