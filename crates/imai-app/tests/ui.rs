// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Headless UI tests through the accessibility tree (no GPU needed).

mod common;

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use imai_app::app::EMPTY_TITLE;
use imai_app::{AppOptions, ImaiApp};

fn harness(theme: egui::Theme) -> Harness<'static, ImaiApp> {
    Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1280.0, 800.0])
        .with_theme(theme)
        .build_eframe(|cc| {
            ImaiApp::new(
                &cc.egui_ctx,
                AppOptions {
                    jpeg_photos: true,
                    reduced_motion: true,
                    ..AppOptions::default()
                },
            )
        })
}

#[test]
fn empty_state_shows_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut h = harness(theme);
        h.run();
        h.get_by_label(EMPTY_TITLE);
        h.get_by_label("Press ? for keyboard shortcuts.");
        assert_eq!(h.ctx.theme(), theme);
    }
}

#[test]
fn open_shortcut_is_handled_without_blocking() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    h.run();
    // Imai's folder chooser opens; listing happens on a worker.
    h.get_by_role_and_label(Role::Button, "Cull this folder");
    h.get_by_label("Include subfolders");
}

#[test]
fn f1_and_question_mark_toggle_the_shortcuts_sheet() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    assert!(
        h.query_by_label("Peek at 100 %, if set in Settings")
            .is_none()
    );
    h.key_press(egui::Key::F1);
    h.run();
    assert!(
        h.query_by_label("Peek at 100 %, if set in Settings")
            .is_some()
    );
    h.key_press(egui::Key::F1);
    h.run();
    assert!(
        h.query_by_label("Peek at 100 %, if set in Settings")
            .is_none()
    );
    h.key_press(egui::Key::Questionmark);
    h.run();
    assert!(
        h.query_by_label("Peek at 100 %, if set in Settings")
            .is_some()
    );
}

#[test]
fn open_button_is_reachable_by_role() {
    let mut h = harness(egui::Theme::Light);
    h.run();
    let by = egui_kittest::kittest::by()
        .role(Role::Button)
        .label_contains("Cull a folder");
    assert!(
        h.query_all(by).count() >= 1,
        "an 'Open folder' button exists"
    );
}

#[test]
fn close_button_hides_the_shortcuts_sheet() {
    let mut h = harness(egui::Theme::Light);
    h.run();
    h.key_press(egui::Key::F1);
    h.run();
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    assert!(
        h.query_by_label("Peek at 100 %, if set in Settings")
            .is_none()
    );
}

#[test]
fn toolbar_icon_buttons_have_accessible_names() {
    // Image-only buttons have no text, so a screen reader announces just "button" unless the
    // name is set explicitly. Tooltips are not names.
    let mut h = harness(egui::Theme::Dark);
    h.run();
    for name in [
        "Cull a folder (Ctrl+O)",
        "Cull from a card (Ctrl+I)",
        "Pick (P)",
        "Reject (X)",
        "Clear decision (U)",
        "Undo (Ctrl+Z)",
        "Zoom to 100 % (Z)",
        "Info (I)",
        "Histogram (Shift+H)",
        "Close-up (/)",
        "Settings (Ctrl+,)",
    ] {
        let by = egui_kittest::kittest::by().role(Role::Button).label(name);
        assert!(h.query(by).is_some(), "no button named {name:?}");
    }
}

#[test]
fn menu_bar_has_file_options_preferences_about() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    for menu in ["File", "Options", "Preferences", "About"] {
        h.get_by_role_and_label(Role::Button, menu);
    }
    let open_buttons = || {
        egui_kittest::kittest::by()
            .role(Role::Button)
            .label_contains("Cull a folder")
    };
    // The empty state's button and the toolbar's "Cull a folder (Ctrl+O)".
    assert_eq!(h.query_all(open_buttons()).count(), 2);
    h.get_by_role_and_label(Role::Button, "File").click();
    h.run();
    // The menu adds a second "Open folder" button; pick it by where it is (the menu drops
    // down under the menu bar, the empty-state button sits mid-window), so the test cannot
    // pass by clicking the empty-state button instead.
    let entry = h
        .query_all(open_buttons())
        .find(|n| {
            n.rect().top() < 10.0 * imai_app::theme::UNIT
                && n.rect().top() > 4.0 * imai_app::theme::UNIT
                && n.rect().width() > 8.0 * imai_app::theme::UNIT
        })
        .expect("an Open folder entry in the File menu");
    entry.click();
    h.run();
    h.get_by_label("Include subfolders");
    assert!(
        h.query_by_label_contains("Sort a folder…").is_some(),
        "the empty state's own button is still there"
    );
}

#[test]
fn motion_preference_turns_animation_on_and_off() {
    // The harness starts with the OS asking for reduced motion.
    let mut h = harness(egui::Theme::Dark);
    h.run();
    assert!(h.ctx.global_style().animation_time.abs() < f32::EPSILON);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    h.run();
    h.get_by_role_and_label(Role::Button, "Full").click();
    h.run();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        assert!(h.ctx.style_of(theme).animation_time > 0.0, "{theme:?}");
    }
    h.get_by_role_and_label(Role::Button, "Reduce").click();
    h.run();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        assert!(h.ctx.style_of(theme).animation_time.abs() < f32::EPSILON);
    }
    // Changing motion keeps the chosen theme.
    h.get_by_role_and_label(Role::Button, "Light").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Full").click();
    h.run();
    assert_eq!(h.ctx.theme(), egui::Theme::Light);
}

#[test]
fn preferences_open_from_the_keyboard_and_change_the_theme() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    h.run();
    h.get_by_label("Appearance");
    h.get_by_role_and_label(Role::Button, "Light").click();
    h.run();
    h.run();
    assert_eq!(
        h.ctx.options(|o| o.theme_preference),
        egui::ThemePreference::Light
    );
}

#[test]
fn about_shows_version_and_licence() {
    let mut h = harness(egui::Theme::Light);
    h.run();
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run();
    h.get_by_label("About Imai").click();
    h.run();
    h.get_by_label(concat!("Version ", env!("CARGO_PKG_VERSION")));
    h.get_by_label("Inter typeface");
    h.get_by_label(
        "Imai is free software under the GNU General Public License, version 3 or later. It \
         comes with no warranty.",
    );
    // NOTICE.txt is Imai 1.x's and lists none of the Rust libraries, so it is not cited.
    assert!(h.query_by_label_contains("NOTICE.txt").is_none());
}

#[test]
fn options_menu_hides_the_status_bar() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    assert!(h.query_by_label("No folder open").is_some());
    h.get_by_role_and_label(Role::Button, "Options").click();
    h.run();
    h.get_by_label("Status bar").click();
    h.run();
    assert!(h.query_by_label("No folder open").is_none());
}

#[test]
fn shortcuts_are_spelled_out() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    h.key_press(egui::Key::F1);
    h.run();
    h.get_by_label("Ctrl+,");
    assert!(h.query_by_label("Ctrl+Comma").is_none());
}

/// The full-screen commands the app sent in the last frame.
fn fullscreen_commands(h: &Harness<'_, ImaiApp>) -> Vec<bool> {
    h.output()
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map(|v| {
            v.commands
                .iter()
                .filter_map(|c| match c {
                    egui::ViewportCommand::Fullscreen(f) => Some(*f),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn f11_follows_the_window_when_it_leaves_full_screen_by_itself() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    press_f11(&mut h);
    assert_eq!(fullscreen_commands(&h), [true]);
    // The window system leaves full screen on its own (not through Imai).
    let root = egui::ViewportId::ROOT;
    h.input_mut().viewports.entry(root).or_default().fullscreen = Some(false);
    h.run();
    // One press must go full screen again, not send a no-op "leave full screen".
    press_f11(&mut h);
    assert_eq!(fullscreen_commands(&h), [true]);
}

/// Presses F11 in a single frame, so that frame's output holds the command it sent.
fn press_f11(h: &mut Harness<'_, ImaiApp>) {
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::F11,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
}

#[test]
fn shortcuts_read_cmd_on_macos_everywhere() {
    let mut h = harness(egui::Theme::Dark);
    h.ctx.set_os(egui::os::OperatingSystem::Mac);
    h.run();
    // Toolbar names, the Shortcuts panel and the empty state all follow the platform.
    for name in ["Cull from a card (Cmd+I)", "Settings (Cmd+,)"] {
        let by = egui_kittest::kittest::by().role(Role::Button).label(name);
        assert!(h.query(by).is_some(), "no button named {name:?}");
    }
    h.key_press(egui::Key::F1);
    h.run();
    h.get_by_label("Cmd+,");
    assert!(h.query_by_label_contains("Ctrl").is_none());
}

#[test]
fn escape_closes_the_front_window_but_only_the_menu_when_one_is_open() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    h.run();
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run();
    h.get_by_label("About Imai").click();
    h.run();
    assert!(h.query_by_label("Licence").is_some());
    // With a menu open, Escape closes the menu and leaves the windows.
    h.get_by_role_and_label(Role::Button, "Options").click();
    h.run();
    assert!(h.query_by_label("Status bar").is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Status bar").is_none());
    assert!(h.query_by_label("Licence").is_some());
    // Then Escape closes About, and next Preferences.
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Licence").is_none());
    assert!(h.query_by_label("Appearance").is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Appearance").is_none());
}

#[test]
fn licences_window_lists_the_rust_libraries() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run();
    h.get_by_label("Licences and credits").click();
    h.run();
    h.get_by_label("Open-source libraries");
    h.get_by_label_contains("Their licences, with the libraries each covers");
    // The notices are scrolled into view from the top: the generated header shows.
    h.get_by_label("Third-party software in Imai");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Open-source libraries").is_none());

    // The About window's button opens the same window, in front of About.
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run();
    h.get_by_label("About Imai").click();
    h.run();
    h.get_by_label("Licences and credits…").click();
    h.run();
    h.get_by_label("Open-source libraries");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Open-source libraries").is_none());
    assert!(h.query_by_label("Licence").is_some(), "About stays open");
}

#[test]
fn the_keys_are_shown_at_the_start_until_turned_off_and_are_in_settings() {
    const SWITCH: &str = "Show the keys when Imai starts";
    let tmp = tempfile::tempdir().unwrap();
    let start = || {
        let options = AppOptions {
            jpeg_photos: true,
            ask_first: true,
            keys: common::with_a_key(),
            settings_dir: Some(tmp.path().to_path_buf()),
            ..AppOptions::default()
        };
        // The smallest window: nothing may be cut off.
        Harness::builder()
            // A worker may ask for a frame at any time.
            .with_max_steps(20)
            .with_size([960.0, 600.0])
            .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()))
    };
    let mut h = start();
    h.run();
    for what in [
        "Pick, reject, clear",
        "Close the front window, or fit",
        "Got it",
    ] {
        let r = h.get_by_label(what).rect();
        assert!(r.min.x > 0.0 && r.min.y > 0.0, "{what} {r:?}");
        assert!(r.max.x < 960.0 && r.max.y < 600.0, "{what} {r:?}");
    }
    h.get_by_label(SWITCH).click();
    h.run();
    assert!(!h.state().settings.keys_at_start);
    h.get_by_label("Got it").click();
    h.run();
    assert!(h.query_by_label("Got it").is_none());
    // Still there from Settings.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    h.run();
    h.get_by_label("Keyboard shortcuts…").click();
    h.run();
    h.get_by_label("Got it");
    drop(h);
}

#[test]
fn without_a_key_an_ai_is_offered_after_the_shortcuts_until_there_is_one() {
    use imai_app::ai::{Keys as _, KeysFrom, SessionKeys};
    let tmp = tempfile::tempdir().unwrap();
    let keys = std::sync::Arc::new(SessionKeys::default());
    let start = || {
        let options = AppOptions {
            jpeg_photos: true,
            ask_first: true,
            keys: KeysFrom(std::sync::Arc::clone(&keys) as _),
            settings_dir: Some(tmp.path().to_path_buf()),
            ..AppOptions::default()
        };
        let mut h = Harness::builder()
            .with_max_steps(20)
            .with_size([960.0, 600.0])
            .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()));
        let t = std::time::Instant::now();
        // The shortcuts come first.
        h.step();
        assert!(h.query_by_label("Not now").is_none());
        h.get_by_label("Got it").click();
        h.step();
        h.step();
        while !h.state().asks_for_key()
            && h.query_by_label("Next").is_none()
            && t.elapsed().as_secs() < 20
        {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.run();
        h
    };
    for _ in 0..2 {
        // Every time, until there is a key.
        let mut h = start();
        assert!(h.state().asks_for_key());
        assert!(h.query_by_label("Next").is_none(), "the next one waits");
        h.get_by_label("How do I get a key?").click();
        h.run();
        for (service, step) in [
            ("OpenAI", "2.  Under Billing, add your payment details"),
            ("Claude", "1.  Open the Claude Console"),
            ("Google Gemini", "1.  Open Google AI Studio"),
        ] {
            h.get_by_label(service).click();
            h.run();
            h.get_by_label_contains(step);
            // All of it fits the smallest window.
            for what in ["Not now", "Open the page in the browser", "Save key"] {
                let r = h.get_by_label(what).rect();
                assert!(r.min.y > 0.0 && r.max.y < 600.0, "{service} {what} {r:?}");
            }
        }
        h.get_by_label("Not now").click();
        h.run();
        assert!(!h.state().asks_for_key());
        assert!(!h.state().settings.ai.on, "nothing was chosen");
        h.get_by_label("Next");
    }
    let mut h = start();
    h.get_by_label("Claude").click();
    h.run();
    h.get_by_role(Role::PasswordInput).click();
    h.run();
    h.get_by_role(Role::PasswordInput)
        .type_text("sk-pretend-key");
    h.run();
    h.get_by_label("Save key").click();
    let t = std::time::Instant::now();
    while h.query_by_label("Done").is_none() && t.elapsed().as_secs() < 20 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // The window has grown by a line.
    h.run();
    h.get_by_label("Done").click();
    h.run();
    let ai = &h.state().settings.ai;
    assert_eq!((ai.service.as_str(), ai.on), ("claude", true));
    assert!(keys.get("claude").unwrap().is_some());
    drop(h);
    // Never again.
    let h = start();
    assert!(!h.state().asks_for_key());
    h.get_by_label("Next");
}

#[test]
fn the_basic_settings_and_the_burst_views_are_asked_until_answered_and_fit_the_window() {
    use imai_app::settings::{BurstView, CullBy};
    let tmp = tempfile::tempdir().unwrap();
    let start = || {
        let options = AppOptions {
            jpeg_photos: true,
            ask_first: true,
            keys: common::with_a_key(),
            settings_dir: Some(tmp.path().to_path_buf()),
            ..AppOptions::default()
        };
        let mut h = Harness::builder()
            .with_max_steps(20)
            .with_size([960.0, 600.0])
            .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()));
        h.step();
        h.get_by_label("Got it").click();
        let t = std::time::Instant::now();
        // Whether there is a key is looked up meanwhile.
        while h.state().is_looking_for_key() && t.elapsed().as_secs() < 20 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.run();
        h
    };
    let inside = |h: &Harness<'_, ImaiApp>, what: &str| {
        let r = h.get_by_label(what).rect();
        assert!(r.min.x > 0.0 && r.min.y > 0.0, "{what} {r:?}");
        assert!(r.max.x < 960.0 && r.max.y < 600.0, "{what} {r:?}");
    };
    let mut h = start();
    for what in ["Group by group", "Next"] {
        inside(&h, what);
    }
    h.get_by_label("Next").click();
    h.run();
    for what in [
        "Before, now, next",
        "Row of faces",
        "The better one stays",
        "All, then a shortlist",
        "Only the filmstrip",
        "Use “Before, now, next”",
    ] {
        inside(&h, what);
    }
    // Closed without a choice: asked again, and the basic settings are not.
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Row of faces").is_none());
    assert_eq!(h.state().settings.burst_view, None);
    assert_eq!(h.state().settings.cull_by, Some(CullBy::Groups));
    h.state_mut().finish();
    drop(h);
    let mut h = start();
    assert!(h.query_by_label("Next").is_none());
    h.get_by_label("Row of faces").click();
    h.run();
    h.get_by_label("Use “Row of faces”").click();
    h.run();
    assert_eq!(h.state().settings.burst_view, Some(BurstView::Ribbon));
    h.state_mut().finish();
    drop(h);
    let h = start();
    for gone in ["Next", "Row of faces"] {
        assert!(h.query_by_label(gone).is_none(), "{gone}");
    }
}

fn rest(h: &mut Harness<'_, ImaiApp>) {
    for _ in 0..20 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A list of releases that is counted whenever it is asked for.
struct Releases(&'static str, std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl imai_id::lists::Fetch for Releases {
    fn get(&self, url: &str) -> Result<Vec<u8>, imai_id::IdError> {
        assert_eq!(url, imai_id::updates::RELEASES);
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.0.is_empty() {
            return Err(imai_id::IdError::Network("no internet".to_owned()));
        }
        Ok(self.0.as_bytes().to_vec())
    }
}

#[test]
fn a_newer_imai_is_told_at_the_start_unless_the_user_says_no() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    const NEW: &str = r#"[{"tag_name":"v99.0.0","assets":[
        {"name":"Imai-Setup-99.0.0-x64.exe","size":815000000},
        {"name":"Imai-99.0.0-linux.tar.gz","size":815000000}]}]"#;
    let tmp = tempfile::tempdir().unwrap();
    let start = |list: &'static str| {
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let net = Releases(list, std::sync::Arc::clone(&asked));
        let options = AppOptions {
            jpeg_photos: true,
            updates: imai_app::UpdatesFrom(Some(std::sync::Arc::new(net))),
            settings_dir: Some(tmp.path().to_path_buf()),
            ..AppOptions::default()
        };
        let mut h = Harness::builder()
            .with_max_steps(20)
            .with_size([960.0, 600.0])
            .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()));
        rest(&mut h);
        (h, asked)
    };
    // Nothing is asked before the user has seen the switch.
    let (mut h, asked) = start(NEW);
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    h.state_mut().settings.basics_seen = true;
    rest(&mut h);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(h.state().newer_version(), Some("99.0.0"));
    h.get_by_label("Download it  (815 MB)");
    h.get_by_label("Later").click();
    rest(&mut h);
    assert!(h.query_by_label("Later").is_none());
    // It can be opened again beside the menus; skipped, it is gone for good.
    h.get_by_label("Imai 99.0.0 is here").click();
    rest(&mut h);
    h.get_by_label("Skip this version").click();
    rest(&mut h);
    assert!(h.query_by_label_contains("99.0.0").is_none());
    h.state_mut().finish();
    drop(h);
    let (mut h, asked) = start(NEW);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(h.query_by_label_contains("99.0.0").is_none());
    // Asked for, it says what there is.
    h.state_mut().look_for_updates();
    rest(&mut h);
    h.get_by_label("Skip this version");
    h.key_press(egui::Key::Escape);
    rest(&mut h);
    h.state_mut().finish();
    drop(h);
    // Without internet the start says nothing, and the check says so.
    let (mut h, asked) = start("");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(h.query_by_label("Try again").is_none());
    h.state_mut().look_for_updates();
    rest(&mut h);
    h.get_by_label("Try again");
    h.key_press(egui::Key::Escape);
    rest(&mut h);
    h.state_mut().settings.look_for_updates = false;
    h.state_mut().finish();
    drop(h);
    let (_h, asked) = start(NEW);
    assert_eq!(asked.load(Ordering::SeqCst), 0, "turned off");
}
