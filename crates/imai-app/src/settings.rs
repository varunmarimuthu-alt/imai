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

/// How a panel in the right-hand panel looks. (Settings from earlier versions also hold
/// `docked` and `pos`, from when panels could float; they are ignored.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelState {
    /// Shown.
    pub open: bool,
    /// Folded to its header.
    pub collapsed: bool,
}

/// Every panel's default: open and unfolded.
impl Default for PanelState {
    fn default() -> Self {
        Self {
            open: true,
            collapsed: false,
        }
    }
}

/// How the photos are gone through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CullBy {
    /// One after the other.
    All,
    /// Burst by burst.
    Groups,
}

/// What is culled, and what the keepers are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Files {
    /// RAW files, and nothing else is kept.
    Raw,
    /// RAW files; the camera's JPEG beside a keeper is kept too.
    RawAndJpeg,
    /// JPEGs; RAW files are left out.
    Jpeg,
}

/// What Imai changes to when the photo in hand is part of a burst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BurstView {
    /// Nothing else: the photo and the filmstrip, as for a single shot.
    #[default]
    Filmstrip,
    /// The faces before, now and next, beside the photo.
    Neighbours,
    /// The faces of the burst in a row, instead of the filmstrip.
    Ribbon,
    /// Two at a time: the better one stays.
    Winner,
    /// All faces at once; those clicked come up large.
    Shortlist,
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
    /// Which JPEGs without a RAW are photos of their own: by default those of a pre-capture
    /// burst, which exist only as JPEG. Under a new name in the file since 29 December 2026.
    #[serde(rename = "jpegs_without_raw")]
    pub standalone_jpegs: StandaloneJpegs,
    /// Include subfolders when opening a folder.
    pub recursive: bool,
    /// Move to the next photo after a decision.
    pub auto_advance: bool,
    /// All photos, or group by group; `None` until the user has been asked.
    pub cull_by: Option<CullBy>,
    /// Every key in one window when Imai starts.
    pub keys_at_start: bool,
    /// Panels by name ("info", "histogram", "close-up"), positions included.
    pub panels: BTreeMap<String, PanelState>,
    /// The last folder saved to, offered first next time.
    pub last_output: Option<String>,
    /// Each shoot's keepers get a folder of their own in here.
    pub keepers_home: Option<String>,
    /// The last folder opened.
    pub last_input: Option<String>,
    /// The folders of the searchable library.
    pub library: Vec<String>,
    /// Copy on each decision (live) or only on Save (batch).
    pub save_mode: imai_cull::worker::SaveMode,
    /// Copy rejects into `Rejects/` too.
    pub copy_rejects: bool,
    /// Copy the camera's JPEG beside a picked RAW too: off, as Imai picks RAW files.
    pub copy_jpegs: bool,
    /// The image editors used after culling, so the XMP sidecars suit them.
    pub editors: Vec<Editor>,
    /// The right-hand panel's share of the window's width, whatever the window's size.
    pub side_share: f32,
    /// The filmstrip's share of the window's height.
    pub strip_share: f32,
    /// The filmstrip shown (S).
    pub show_filmstrip: bool,
    /// The longest gap between frames of one burst, in seconds.
    pub burst_gap: f64,
    /// Focus peaking's colour.
    pub peaking_colour: PeakingColour,
    /// Focus peaking's sensitivity.
    pub peaking_sensitivity: imai_vision::overlay::Sensitivity,
    /// Hold Space to peek at 100 %; off, Space goes to the next photo (Imai 1's default).
    pub space_peek: bool,
    /// The first pass: suggest each moment's sharpest frame and mark soft frames.
    pub first_pass: bool,
    /// …and also reject the soft frames, moved to the end of the filmstrip until confirmed.
    pub first_pass_rejects: bool,
    /// Naming: the town typed for photos without GPS; empty uses each photo's GPS.
    pub naming_place: String,
    /// The second opinion on picks the offline engine is unsure of: off unless turned on.
    pub ai: crate::ai::AiChoice,
    /// The AI asked when that one gives no answer (`on`: there is one).
    pub ai_backup: crate::ai::AiChoice,
    /// Learn from the names the user confirms.
    pub learn: bool,
    /// Learn from every pick and reject what the user keeps, for Autopick.
    pub learn_culling: bool,
    /// Autopick picks as the user would, once it has learned that.
    pub autopick_mine: bool,
    /// Cull with the mouse: on the photo, a left click picks and a right click rejects.
    pub mouse_cull: bool,
    /// What a burst is looked at with; `None` until the user has chosen.
    pub burst_view: Option<BurstView>,
    /// A keeper is suggested in each burst; `None` until the user has been asked.
    pub suggest_keepers: Option<bool>,
    /// The basic settings were gone through at the start.
    pub basics_seen: bool,
    /// A newer Imai is looked for at every start.
    pub look_for_updates: bool,
    /// The newer version the user does not want to hear of.
    pub update_skipped: Option<String>,
    /// Thin circles around the face and the eye in the Close-up.
    pub face_circles: bool,
    /// Score every photo in the background.
    pub score: bool,
    /// Field Notes open by themselves once every photo is decided.
    pub notes_when_done: bool,
    /// When culling is done, the keepers are saved and sorting is offered by itself.
    pub finish_by_itself: bool,
    /// The score's weights follow the user's picks.
    pub score_learns: bool,
    /// The models may run on the graphics card.
    pub graphics_card: bool,
    /// Autopick is offered: off unless turned on, as the user decides.
    pub autopick: bool,
    /// What Autopick picks.
    pub autopick_rules: imai_vision::autopick::Rules,
}

/// An image editor the culled photos go to next. Each reads XMP sidecars its own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Editor {
    /// Lightroom Classic and Lightroom.
    Lightroom,
    /// Photoshop's Camera Raw and Bridge.
    CameraRaw,
    /// Capture One.
    CaptureOne,
    /// darktable (reads `DSC_0001.xmp` on import).
    Darktable,
    /// digiKam (`DSC_0001.NEF.xmp` by default, its own colour-label field).
    Digikam,
    /// Photo Mechanic.
    PhotoMechanic,
    /// ON1 Photo RAW.
    On1,
    /// Any other editor reading Lightroom-style sidecars.
    Other,
}

impl Editor {
    /// Every editor, in the order Settings lists them.
    pub const ALL: [Editor; 8] = [
        Editor::Lightroom,
        Editor::CameraRaw,
        Editor::CaptureOne,
        Editor::Darktable,
        Editor::Digikam,
        Editor::PhotoMechanic,
        Editor::On1,
        Editor::Other,
    ];

    /// Its name in Settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lightroom => "Lightroom",
            Self::CameraRaw => "Camera Raw / Bridge",
            Self::CaptureOne => "Capture One",
            Self::Darktable => "darktable",
            Self::Digikam => "digiKam",
            Self::PhotoMechanic => "Photo Mechanic",
            Self::On1 => "ON1 Photo RAW",
            Self::Other => "Other (Lightroom-style sidecars)",
        }
    }
}

/// The sidecars to write for a set of editors. With none chosen, Lightroom-style, which most
/// editors read.
pub fn sidecars_for(editors: &[Editor]) -> imai_cull::ledger::Sidecars {
    let digikam = editors.contains(&Editor::Digikam);
    let others = editors.iter().any(|e| *e != Editor::Digikam);
    imai_cull::ledger::Sidecars {
        stem: others || editors.is_empty(),
        with_extension: digikam,
        extras: imai_cull::xmp::Extras {
            urgency: editors.contains(&Editor::CaptureOne),
            digikam,
            ..Default::default()
        },
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeSetting::System,
            cache_mb: 0,
            read_ahead: 3,
            standalone_jpegs: StandaloneJpegs::default(),
            recursive: false,
            auto_advance: true,
            cull_by: None,
            keys_at_start: true,
            panels: BTreeMap::new(),
            last_output: None,
            keepers_home: None,
            last_input: None,
            library: Vec::new(),
            save_mode: imai_cull::worker::SaveMode::Live,
            copy_rejects: false,
            copy_jpegs: false,
            editors: vec![Editor::Lightroom],
            side_share: SIDE_SHARE.1,
            strip_share: STRIP_SHARE.1,
            show_filmstrip: true,
            burst_gap: imai_vision::BURST_GAP_DEFAULT,
            peaking_colour: PeakingColour::default(),
            peaking_sensitivity: imai_vision::overlay::Sensitivity::default(),
            space_peek: false,
            first_pass: true,
            first_pass_rejects: false,
            naming_place: String::new(),
            ai: crate::ai::AiChoice::default(),
            ai_backup: crate::ai::AiChoice::default(),
            learn: true,
            learn_culling: true,
            autopick_mine: true,
            mouse_cull: false,
            score: true,
            notes_when_done: true,
            finish_by_itself: true,
            burst_view: None,
            suggest_keepers: None,
            basics_seen: false,
            look_for_updates: true,
            update_skipped: None,
            face_circles: true,
            score_learns: false,
            graphics_card: true,
            autopick: false,
            autopick_rules: imai_vision::autopick::Rules::default(),
        }
    }
}

/// The right-hand panel's share of the window's width: least, usual, most.
pub const SIDE_SHARE: (f32, f32, f32) = (0.18, 0.25, 0.45);
/// The filmstrip's share of its height.
pub const STRIP_SHARE: (f32, f32, f32) = (0.09, 0.14, 0.35);

/// The settings file's name.
pub const FILE: &str = "settings.json";

/// Read-ahead choices in Settings (photos).
pub const READ_AHEAD: (u8, u8) = (1, 8);

/// Image cache choices in Settings when not automatic (MB).
pub const CACHE_MB: (u32, u32) = (256, 16_384);

impl Settings {
    /// What can be read of settings that as a whole cannot: a value that is damaged, or one that
    /// another version of Imai writes in its own way, loses the user that one choice only.
    fn mended(bytes: &[u8]) -> Self {
        let mut good = Self::default();
        let Ok(serde_json::Value::Object(saved)) = serde_json::from_slice(bytes) else {
            return good;
        };
        for (name, value) in saved {
            let Ok(mut all) = serde_json::to_value(&good) else {
                break;
            };
            if let Some(o) = all.as_object_mut() {
                o.insert(name, value);
            }
            good = serde_json::from_value(all).unwrap_or(good);
        }
        good
    }

    /// Parses saved settings; anything missing or unreadable falls back to the defaults.
    pub fn from_json(bytes: &[u8]) -> Self {
        let mut s: Self = serde_json::from_slice(bytes).unwrap_or_else(|e| {
            tracing::warn!(op = "load_settings", error = %e, "settings damaged; keeping what can be read");
            Self::mended(bytes)
        });
        s.ai.mend();
        for (share, (least, usual, most)) in [
            (&mut s.side_share, SIDE_SHARE),
            (&mut s.strip_share, STRIP_SHARE),
        ] {
            *share = if share.is_finite() {
                share.clamp(least, most)
            } else {
                usual
            };
        }
        s.ai_backup.mend();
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

    /// Every panel and the filmstrip, open, unfolded and at their usual sizes.
    pub fn show_all_panels(&mut self) {
        self.panels.clear();
        self.show_filmstrip = true;
        self.side_share = SIDE_SHARE.1;
        self.strip_share = STRIP_SHARE.1;
    }

    /// What is culled, and what the keepers are.
    pub fn files(&self) -> Files {
        match (self.standalone_jpegs, self.copy_jpegs) {
            (StandaloneJpegs::Only, _) => Files::Jpeg,
            (_, true) => Files::RawAndJpeg,
            (_, false) => Files::Raw,
        }
    }

    /// Changes that.
    pub fn set_files(&mut self, files: Files) {
        if files == self.files() {
            return;
        }
        if files == Files::Jpeg {
            // `copy_jpegs` stays: JPEGs kept with RAW files before are still wanted.
            self.standalone_jpegs = StandaloneJpegs::Only;
            return;
        }
        self.copy_jpegs = files == Files::RawAndJpeg;
        if self.standalone_jpegs == StandaloneJpegs::Only {
            self.standalone_jpegs = StandaloneJpegs::default();
        }
    }

    /// A panel's state (default if never saved).
    pub fn panel(&self, name: &str) -> PanelState {
        self.panels.get(name).copied().unwrap_or_default()
    }

    /// The AIs to ask, in turn, with the keys kept in `keys`.
    pub fn second(&self, keys: &crate::ai::KeysFrom) -> crate::ai::Second {
        crate::ai::Second {
            choice: self.ai.clone(),
            backup: self
                .ai_backup
                .on
                .then(|| self.ai_backup.clone())
                .filter(|b| b.key_id() != self.ai.key_id()),
            keys: keys.clone(),
        }
    }

    /// The sidecars for the chosen editors.
    pub fn sidecars(&self) -> imai_cull::ledger::Sidecars {
        sidecars_for(&self.editors)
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
                open: false,
                collapsed: true,
            },
        );
        s.read_ahead = 5;
        let back = Settings::from_json(&s.to_json());
        assert_eq!(back, s);
        let partial = Settings::from_json(br#"{"read_ahead": 2}"#);
        assert_eq!(partial.read_ahead, 2);
        assert!(partial.auto_advance);
        assert_eq!(Settings::from_json(b"not json"), Settings::default());
        // One choice that cannot be read does not take the others with it.
        let odd =
            br#"{"read_ahead": 2, "theme": "Sepia", "keepers_home": "D:\\K", "strip_share": []}"#;
        let odd = Settings::from_json(odd);
        assert_eq!((odd.read_ahead, odd.theme), (2, ThemeSetting::System));
        assert_eq!(odd.keepers_home.as_deref(), Some("D:\\K"));
        // Out-of-range values (hand-edited or damaged) come back within Settings' choices.
        let wild = Settings::from_json(br#"{"read_ahead": 255, "cache_mb": 1}"#);
        assert_eq!((wild.read_ahead, wild.cache_mb), (8, 256));
        assert_eq!(Settings::from_json(br#"{"read_ahead": 0}"#).read_ahead, 1);
        assert_eq!(Settings::from_json(br#"{"cache_mb": 0}"#).cache_mb, 0);
    }

    #[test]
    fn what_is_culled_is_one_choice_of_three() {
        let mut s = Settings::default();
        assert_eq!(s.files(), Files::Raw);
        for f in [
            Files::Jpeg,
            Files::RawAndJpeg,
            Files::Raw,
            Files::Jpeg,
            Files::Raw,
        ] {
            s.set_files(f);
            assert_eq!(Settings::from_json(&s.to_json()).files(), f);
        }
        assert_eq!(s, Settings::default());
        s.set_files(Files::RawAndJpeg);
        s.set_files(Files::Jpeg);
        assert!(s.copy_jpegs, "those kept with RAW files stay");
    }

    #[test]
    fn editors_choose_the_sidecars() {
        let lr = sidecars_for(&[Editor::Lightroom]);
        assert!(lr.stem && !lr.with_extension && !lr.extras.urgency && !lr.extras.digikam);
        let dk = sidecars_for(&[Editor::Digikam]);
        assert!(!dk.stem && dk.with_extension && dk.extras.digikam);
        let both = sidecars_for(&[Editor::Darktable, Editor::Digikam, Editor::CaptureOne]);
        assert!(both.stem && both.with_extension && both.extras.urgency && both.extras.digikam);
        assert!(sidecars_for(&[]).stem);
    }
}

/// Focus peaking's colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PeakingColour {
    /// Green, the default: rare in feathers and skies.
    #[default]
    Green,
    /// Red.
    Red,
    /// Yellow.
    Yellow,
    /// Cyan.
    Cyan,
    /// Magenta.
    Magenta,
}

impl PeakingColour {
    /// All of them, in order.
    pub const ALL: [Self; 5] = [
        Self::Green,
        Self::Red,
        Self::Yellow,
        Self::Cyan,
        Self::Magenta,
    ];

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Green => "Green",
            Self::Red => "Red",
            Self::Yellow => "Yellow",
            Self::Cyan => "Cyan",
            Self::Magenta => "Magenta",
        }
    }

    /// Its colour, as RGB.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Green => [60, 255, 90],
            Self::Red => [255, 60, 60],
            Self::Yellow => [255, 230, 40],
            Self::Cyan => [40, 230, 255],
            Self::Magenta => [255, 60, 230],
        }
    }
}
