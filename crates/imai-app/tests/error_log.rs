// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! `logging::init` writes warnings and errors to `errors.*.jsonl` in the log folder.
//! Its own test binary, because `init` installs the global subscriber.

#[test]
fn init_writes_the_error_log() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().to_path_buf();
    let guards = imai_app::logging::init_in(Some(logs.clone()));
    tracing::info!("not an error");
    tracing::warn!(op = "open", file = "clip.mp4", "skipped: not a photo");
    drop(guards);
    let errors: Vec<_> = std::fs::read_dir(&logs)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("errors"))
        .collect();
    assert_eq!(errors.len(), 1, "{logs:?}");
    let text = std::fs::read_to_string(errors[0].path()).unwrap();
    assert!(text.contains("\"Imai started\""), "{text}");
    assert!(text.contains("\"file\":\"clip.mp4\""), "{text}");
    assert!(!text.contains("not an error"), "{text}");
}
