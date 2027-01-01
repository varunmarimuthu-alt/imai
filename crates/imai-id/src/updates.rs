// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether there is a newer Imai: the list of releases on GitHub is read, nothing else. Only the
//! version, the size and the name of the installer are taken from it, each checked to be just
//! that; every address shown or opened is put together here, within Imai's own releases.
//! Nothing is downloaded or run from here. Listed in SECURITY.md.

use std::cmp::Ordering;

use serde::Deserialize;

use crate::IdError;
use crate::lists::Fetch;

/// The list of releases, the newest first.
pub const RELEASES: &str =
    "https://api.github.com/repos/varunmarimuthu-alt/imai/releases?per_page=30";
const PAGE: &str = "https://github.com/varunmarimuthu-alt/imai/releases/";

/// A newer Imai.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// Its version, as "2.1.0".
    pub version: String,
    /// What is new in it.
    pub page: String,
    /// Its installer for this computer, and how large it is, if there is one.
    pub installer: Option<(String, u64)>,
}

/// A version that can be compared with another (semantic versioning, without build numbers).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    main: [u64; 3],
    /// "alpha.1": before the version itself. Empty for a finished one.
    before: Vec<String>,
}

impl Version {
    fn of(text: &str) -> Option<Self> {
        let (main, before) = text.split_once('-').unwrap_or((text, ""));
        let mut parts = main.split('.').map(|n| {
            let digits = !n.is_empty() && n.len() < 10 && n.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| n.parse::<u64>().ok()).flatten()
        });
        let main = [parts.next()??, parts.next()??, parts.next()??];
        if parts.next().is_some() || text.ends_with('-') {
            return None;
        }
        let before: Vec<String> = if before.is_empty() {
            Vec::new()
        } else {
            before.split('.').map(str::to_owned).collect()
        };
        let plain = |s: &String| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
        (before.iter().all(plain) && before.len() < 6).then_some(Self { main, before })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let one = |a: &String, b: &String| match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => a.cmp(b),
        };
        self.main.cmp(&other.main).then_with(|| {
            // The finished version comes after everything before it.
            self.before
                .is_empty()
                .cmp(&other.before.is_empty())
                .then_with(|| {
                    let pairs = self.before.iter().zip(&other.before);
                    let first = pairs.map(|(a, b)| one(a, b)).find(|o| o.is_ne());
                    first.unwrap_or_else(|| self.before.len().cmp(&other.before.len()))
                })
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    #[serde(default)]
    size: u64,
}

/// An installer for a computer with this system (`std::env::consts::OS`).
fn is_installer(name: &str, os: &str) -> bool {
    let plain = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b));
    let end = match os {
        "windows" => ".exe",
        "macos" => ".dmg",
        "linux" => ".tar.gz",
        _ => return false,
    };
    plain && name.len() < 100 && name.starts_with("Imai-") && name.ends_with(end)
}

/// The newest release in `list` that is newer than `have`. Releases marked as not finished are
/// for those who have one that is not finished either.
///
/// # Errors
/// If the list cannot be understood.
pub fn newest(list: &[u8], have: &str, os: &str) -> Result<Option<Update>, IdError> {
    let bad = |e: &dyn std::fmt::Display| IdError::Network(format!("the list of releases: {e}"));
    let releases: Vec<Release> = serde_json::from_slice(list).map_err(|e| bad(&e))?;
    let have = Version::of(have).ok_or_else(|| bad(&"this version has no number"))?;
    let early = !have.before.is_empty();
    let found = releases
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| Some((Version::of(r.tag_name.strip_prefix('v')?)?, r)))
        .filter(|(v, r)| early || (!r.prerelease && v.before.is_empty()))
        .filter(|(v, _)| *v > have)
        .max_by(|a, b| a.0.cmp(&b.0));
    Ok(found.map(|(_, r)| {
        // Letters, digits, dots and one dash: it was read as a version.
        let tag = &r.tag_name;
        let installer = r.assets.iter().find(|a| is_installer(&a.name, os));
        Update {
            version: tag.trim_start_matches('v').to_owned(),
            page: format!("{PAGE}tag/{tag}"),
            installer: installer.map(|a| (format!("{PAGE}download/{tag}/{}", a.name), a.size)),
        }
    }))
}

/// Asks GitHub whether there is a newer Imai than `have`.
///
/// # Errors
/// [`IdError::Network`] if it cannot be reached or its answer cannot be understood.
pub fn look(net: &dyn Fetch, have: &str) -> Result<Option<Update>, IdError> {
    newest(&net.get(RELEASES)?, have, std::env::consts::OS)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    fn list(releases: &[(&str, bool, bool, &[&str])]) -> Vec<u8> {
        let all: Vec<_> = releases
            .iter()
            .map(|(tag, pre, draft, files)| {
                let assets: Vec<_> = files
                    .iter()
                    .map(|f| serde_json::json!({"name": f, "size": 9}))
                    .collect();
                serde_json::json!({
                    "tag_name": tag, "prerelease": pre, "draft": draft, "assets": assets,
                    "html_url": "https://evil.example/", "body": "anything"
                })
            })
            .collect();
        serde_json::to_vec(&all).unwrap()
    }

    fn found(l: &[u8], have: &str) -> Option<String> {
        newest(l, have, "windows").unwrap().map(|u| u.version)
    }

    #[test]
    fn versions_are_in_their_order() {
        let order = [
            "1.3.0",
            "2.0.0-alpha.0",
            "2.0.0-alpha.1",
            "2.0.0-alpha.9",
            "2.0.0-alpha.10",
            "2.0.0-beta",
            "2.0.0-beta.2",
            "2.0.0-rc.1",
            "2.0.0",
            "2.0.1",
            "2.0.10",
            "2.10.0",
            "10.0.0",
        ];
        for (i, a) in order.iter().enumerate() {
            for (j, b) in order.iter().enumerate() {
                let (x, y) = (Version::of(a).unwrap(), Version::of(b).unwrap());
                assert_eq!(x.cmp(&y), i.cmp(&j), "{a} {b}");
            }
        }
        for no in [
            "",
            "2",
            "2.0",
            "2.0.0.0",
            "2.0.x",
            "2.0.0-",
            "2.0.0-a/b",
            "-1.0.0",
            "2.0.0-..",
        ] {
            assert!(Version::of(no).is_none(), "{no}");
        }
    }

    #[test]
    fn only_a_newer_imai_is_offered_and_an_unfinished_one_only_to_those_who_have_one() {
        let l = list(&[
            ("models-v3", true, false, &[]),
            ("v2.1.0-alpha.1", true, false, &[]),
            ("v2.0.0", false, false, &["Imai-Setup-2.0.0-x64.exe"]),
            ("v3.0.0", false, true, &[]),
            ("v1.3.0", false, false, &["Imai-Setup-1.3.0-x64.exe"]),
        ]);
        assert_eq!(found(&l, "2.0.0-alpha.0").as_deref(), Some("2.1.0-alpha.1"));
        assert_eq!(found(&l, "1.3.0").as_deref(), Some("2.0.0"));
        assert_eq!(found(&l, "2.0.0"), None);
        assert_eq!(found(&l, "2.1.0-alpha.1"), None);
        // What is there today: nothing newer than Imai 2.
        let today = list(&[
            ("models-v3", true, false, &[]),
            ("v1.3.0", false, false, &[]),
        ]);
        assert_eq!(found(&today, "2.0.0-alpha.0"), None);
        assert!(newest(b"<html>", "2.0.0", "windows").is_err());
        assert_eq!(found(b"[]", "2.0.0"), None);
    }

    #[test]
    fn addresses_are_always_those_of_imais_own_releases() {
        let files = [
            "../../../someone/else/Imai-x.exe",
            "Other-Setup.exe",
            "Imai-2.0.0.tar.gz",
            "Imai-Setup-2.0.0-x64.exe",
        ];
        let l = list(&[("v2.0.0", false, false, &files)]);
        let u = newest(&l, "1.3.0", "windows").unwrap().unwrap();
        let base = "https://github.com/varunmarimuthu-alt/imai/releases/";
        assert_eq!(u.page, format!("{base}tag/v2.0.0"));
        let file = format!("{base}download/v2.0.0/Imai-Setup-2.0.0-x64.exe");
        assert_eq!(u.installer, Some((file, 9)));
        for tag in ["v2.0.0/../x", "v2.0.0?x=1", "vv2.0.0", "v2.0.0-a b"] {
            assert_eq!(found(&list(&[(tag, false, false, &[])]), "1.0.0"), None);
        }
        let none = newest(&l, "1.3.0", "freebsd").unwrap().unwrap();
        assert_eq!(none.installer, None);
    }
}
