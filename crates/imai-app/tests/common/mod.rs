// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared test helpers: a generated photo folder and a harness that waits for workers.

#![allow(dead_code, clippy::unwrap_used, clippy::missing_panics_doc)]

pub(crate) mod models;
pub(crate) mod pretend_ai;
pub(crate) mod scene;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use imai_app::{AppOptions, ImaiApp};
use imai_raw::fixtures;

/// What [`make_folder`] wrote.
pub(crate) struct Folder {
    pub(crate) _tmp: tempfile::TempDir,
    pub(crate) root: PathBuf,
    /// Photos the filmstrip should show (RAWs and standalone JPEGs).
    pub(crate) photos: usize,
    /// Standalone pre-capture JPEGs among them.
    pub(crate) pre_capture: usize,
}

/// A folder of `n` photos: NEFs (every fifth with a same-name JPEG sidecar), and every tenth a
/// standalone pre-capture JPEG; plus a video and a broken NEF, which are skipped.
pub(crate) fn make_folder(n: usize) -> Folder {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("DCIM");
    std::fs::create_dir_all(&root).unwrap();
    let nef = fixtures::nef(1, 0);
    let nef_v = fixtures::nef(6, 0); // portrait
    let pre = fixtures::nikon_jpeg(true);
    let mut pre_capture = 0;
    for i in 1..=n {
        if i % 10 == 0 {
            std::fs::write(root.join(format!("PRE_{i:04}.JPG")), &pre).unwrap();
            pre_capture += 1;
        } else {
            let body = if i % 7 == 0 { &nef_v } else { &nef };
            std::fs::write(root.join(format!("DSC_{i:04}.NEF")), body).unwrap();
            if i % 5 == 0 {
                std::fs::write(root.join(format!("DSC_{i:04}.JPG")), fixtures::jpeg(64, 48))
                    .unwrap();
            }
        }
    }
    std::fs::write(root.join("clip.MOV"), vec![0u8; 4096]).unwrap();
    std::fs::write(root.join("DSC_9999.NEF"), b"not really a raw file").unwrap();
    Folder {
        _tmp: tmp,
        root,
        photos: n,
        pre_capture,
    }
}

/// An app harness, optionally opening `open` and keeping settings in `settings`.
pub(crate) fn harness(
    theme: egui::Theme,
    open: Option<&Path>,
    settings: Option<&Path>,
) -> Harness<'static, ImaiApp> {
    harness_with(
        theme,
        open,
        settings,
        imai_app::naming::ModelsFrom::default(),
    )
}

/// The same with the species models to use.
pub(crate) fn harness_with(
    theme: egui::Theme,
    open: Option<&Path>,
    settings: Option<&Path>,
    models: imai_app::naming::ModelsFrom,
) -> Harness<'static, ImaiApp> {
    let options = AppOptions {
        jpeg_photos: true,
        splash: false,
        reduced_motion: true,
        settings_dir: settings.map(Path::to_path_buf),
        available_memory: 2 << 30,
        open: open.map(Path::to_path_buf),
        models,
        keys: imai_app::ai::KeysFrom(std::sync::Arc::new(imai_app::ai::SessionKeys::default())),
        updates: imai_app::UpdatesFrom::default(),
        ask_first: false,
    };
    Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1280.0, 800.0])
        .with_theme(theme)
        .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()))
}

/// Steps frames (real time passes, so workers make progress) until `done`, or panics after
/// four minutes: a slow machine runs several of these at once, and one build machine took over two.
pub(crate) fn pump(
    h: &mut Harness<'_, ImaiApp>,
    mut done: impl FnMut(&mut Harness<'_, ImaiApp>) -> bool,
) {
    let t = Instant::now();
    loop {
        h.step();
        if done(h) {
            h.step();
            return;
        }
        assert!(
            t.elapsed() < Duration::from_mins(4),
            "timed out waiting: {}",
            standing(h)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until the folder is open, every photo's metadata is read, and decoding is idle, and
/// closes the box that tells of a damaged file, as a user has to before culling.
pub(crate) fn wait_ready(h: &mut Harness<'_, ImaiApp>) {
    wait_read(h);
    h.step();
    let boxes = ["1 file was skipped", "2 files were skipped"];
    if boxes
        .iter()
        .any(|b| h.query_all_by_label(b).next().is_some())
    {
        h.key_press(egui::Key::Escape);
        h.step();
    }
}

/// The same, with that box left open.
#[allow(dead_code)] // not every test needs it
pub(crate) fn wait_read(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| {
        let app = h.state_mut();
        app.viewer
            .as_mut()
            .is_some_and(|v| v.ready && v.busy() == 0 && v.current_screen_ready())
    });
}

/// Where everything in the background stands, to see what a test waited for in vain.
fn standing(h: &Harness<'_, ImaiApp>) -> String {
    let Some(v) = &h.state().viewer else {
        return "no folder open".into();
    };
    format!(
        "read {}, measured {}, scored {:?}, scoring {}, complete {}, decoding {}, still for {:?}, \
         card gone {}, asked about {:?}, chooser {:?}, output {:?} ({:?}, attaching {}), decided {:?}, step {:?}",
        v.ready,
        v.analysis.complete(),
        v.scored(),
        v.notes.is_running(),
        v.scores_complete(),
        v.busy(),
        v.looked_at_for(),
        v.card_gone,
        h.state().asks_about_card(),
        h.state().picker_purpose(),
        v.cull.output(),
        v.cull.output_error,
        v.cull.is_attaching(),
        v.decided(),
        h.state().finish_step(),
    )
}

/// Keys with one already saved: nobody is asked for one at the start.
#[allow(dead_code)] // not in every test
pub(crate) fn with_a_key() -> imai_app::ai::KeysFrom {
    use imai_app::ai::Keys as _;
    let keys = imai_app::ai::SessionKeys::default();
    keys.set("gemini", Some("pretend")).unwrap();
    imai_app::ai::KeysFrom(std::sync::Arc::new(keys))
}

/// Renames a folder: a card taken out, or put back. Windows refuses while a file in it is being
/// read, which takes a moment.
#[allow(dead_code)] // not every test needs it
pub(crate) fn rename(from: &std::path::Path, to: &std::path::Path) {
    let t = Instant::now();
    while let Err(e) = std::fs::rename(from, to) {
        assert!(t.elapsed() < Duration::from_secs(30), "{e}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
