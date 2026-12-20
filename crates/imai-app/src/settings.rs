// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The settings Imai keeps between sessions, saved as `settings.json` through [`crate::storage`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::library::StandaloneJpegs;

/// Light, dark or follow the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeSetting {
    /// Follow the operating system.
    #[default]
    System,
    /// Always dark.
    Dark,
    /// Always light.
    Light,
}

impl ThemeSetting {
    /// As egui's preference.
    pub fn pref(self) -> egui::ThemePreference {
        match self {
            Self::System => egui::ThemePreference::System,
            Self::Dark => egui::ThemePreference::Dark,
            Self::Light => egui::ThemePreference::Light,
        }
    }
}

/// Where a floating panel is and how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PanelState {
    /// Shown.
    pub open: bool,
    /// Folded to its header.
    pub collapsed: bool,
    /// Docked to the right edge instead of floating.
    pub docked: bool,
    /// Top-left corner when floating, in points; `None` until moved.
    pub pos: Option<[f32; 2]>,
}

/// Every panel's default: open, floating, at its default place.
impl Default for PanelState {
    fn default() -> Self {
        Self {
            open: true,
            collapsed: false,
            docked: false,
            pos: None,
        }
    }
}

/// The saved settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
// Independent switches, each a checkbox in Settings.
#[allow(clippy::struct_excessive_bools)]
pub struct Settings {
    /// Theme.
    pub theme: ThemeSetting,
    /// Total image cache in megabytes; `0` means automatic (a quarter of free memory).
    pub cache_mb: u32,
    /// Photos decoded ahead of the current one (the previous one is always kept).
    pub read_ahead: u8,
    /// Which standalone JPEGs show in the filmstrip.
    pub standalone_jpegs: StandaloneJpegs,
    /// Include subfolders when opening a folder.
    pub recursive: bool,
    /// Move to the next photo after a decision.
    pub auto_advance: bool,
    /// Panels by name ("info", "histogram", "close-up"), positions included.
    pub panels: BTreeMap<String, PanelState>,
    /// The panels' defaults, restored by Settings → Reset panels.
    pub panel_defaults_docked: bool,
    /// The last folder saved to, offered first next time.
    pub last_output: Option<String>,
    /// The last folder opened.
    pub last_input: Option<String>,
    /// Copy on each decision (live) or only on Save (batch).
    pub save_mode: imai_cull::worker::SaveMode,
    /// Copy rejects into `Rejects/` too.
    pub copy_rejects: bool,
    /// Import: the working folder.
    pub import_working: Option<String>,
    /// Import: the backup folder, if a backup is made.
    pub import_backup: Option<String>,
    /// Import: make a backup copy.
    pub import_backup_on: bool,
    /// Import: the renaming template.
    pub import_template: String,
    /// Import: file into date folders.
    pub import_date_folders: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeSetting::System,
            cache_mb: 0,
            read_ahead: 3,
            standalone_jpegs: StandaloneJpegs::All,
            recursive: false,
            auto_advance: true,
            panels: BTreeMap::new(),
            panel_defaults_docked: false,
            last_output: None,
            last_input: None,
            save_mode: imai_cull::worker::SaveMode::Live,
            copy_rejects: false,
            import_working: None,
            import_backup: None,
            import_backup_on: false,
            import_template: imai_cull::import::DEFAULT_TEMPLATE.to_owned(),
            import_date_folders: true,
        }
    }
}

/// The settings file's name.
pub const FILE: &str = "settings.json";

/// Read-ahead choices in Settings (photos).
pub const READ_AHEAD: (u8, u8) = (1, 8);

/// Image cache choices in Settings when not automatic (MB).
pub const CACHE_MB: (u32, u32) = (256, 16_384);

impl Settings {
    /// Parses saved settings; anything missing or unreadable falls back to the defaults.
    pub fn from_json(bytes: &[u8]) -> Self {
        let mut s: Self = serde_json::from_slice(bytes).unwrap_or_else(|e| {
            tracing::warn!(op = "load_settings", error = %e, "settings unreadable; using defaults");
            Self::default()
        });
        // Keep hand-edited or damaged values within what Settings offers: the photos the UI
        // wants are never evicted from the cache, so a huge read-ahead would hold that many
        // screen previews in memory whatever the cache size.
        s.read_ahead = s.read_ahead.clamp(READ_AHEAD.0, READ_AHEAD.1);
        if s.cache_mb != 0 {
            s.cache_mb = s.cache_mb.clamp(CACHE_MB.0, CACHE_MB.1);
        }
        s
    }

    /// As JSON.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    /// A panel's state (default if never saved).
    pub fn panel(&self, name: &str) -> PanelState {
        self.panels.get(name).copied().unwrap_or(PanelState {
            docked: self.panel_defaults_docked,
            ..PanelState::default()
        })
    }

    /// The cache size in bytes, given the memory available now.
    pub fn cache_bytes(&self, available: u64) -> usize {
        if self.cache_mb == 0 {
            crate::pipeline::default_cache_bytes(available)
        } else {
            usize::try_from(self.cache_mb)
                .unwrap_or(usize::MAX)
                .saturating_mul(1 << 20)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults_for_missing_fields() {
        let mut s = Settings::default();
        s.panels.insert(
            "info".into(),
            PanelState {
                pos: Some([12.0, 34.0]),
                ..PanelState::default()
            },
        );
        s.read_ahead = 5;
        let back = Settings::from_json(&s.to_json());
        assert_eq!(back, s);
        let partial = Settings::from_json(br#"{"read_ahead": 2}"#);
        assert_eq!(partial.read_ahead, 2);
        assert!(partial.auto_advance);
        assert_eq!(Settings::from_json(b"not json"), Settings::default());
        // Out-of-range values (hand-edited or damaged) come back within Settings' choices.
        let wild = Settings::from_json(br#"{"read_ahead": 255, "cache_mb": 1}"#);
        assert_eq!((wild.read_ahead, wild.cache_mb), (8, 256));
        assert_eq!(Settings::from_json(br#"{"read_ahead": 0}"#).read_ahead, 1);
        assert_eq!(Settings::from_json(br#"{"cache_mb": 0}"#).cache_mb, 0);
    }
}
