// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Headless UI tests through the accessibility tree (no GPU needed).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use imai_app::app::EMPTY_TITLE;
use imai_app::{AppOptions, ImaiApp};

fn harness(theme: egui::Theme) -> Harness<'static, ImaiApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_theme(theme)
        .build_eframe(|cc| {
            ImaiApp::new(
                &cc.egui_ctx,
                AppOptions {
                    reduced_motion: true,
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
        h.get_by_label("Show or hide this panel");
        assert_eq!(h.ctx.theme(), theme);
    }
}

#[test]
fn open_shortcut_is_handled_without_blocking() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    h.run();
    h.get_by_label("Opening folders arrives in Part 2.");
}

#[test]
fn f1_toggles_the_shortcuts_panel() {
    let mut h = harness(egui::Theme::Dark);
    h.run();
    assert!(h.query_by_label("Pick").is_some());
    h.key_press(egui::Key::F1);
    h.run();
    assert!(h.query_by_label("Pick").is_none());
}

#[test]
fn open_button_is_reachable_by_role() {
    let mut h = harness(egui::Theme::Light);
    h.run();
    let by = egui_kittest::kittest::by()
        .role(Role::Button)
        .label_contains("Open folder");
    assert!(h.query(by).is_some(), "an 'Open folder' button exists");
}

#[test]
fn close_button_hides_the_shortcuts_panel() {
    let mut h = harness(egui::Theme::Light);
    h.run();
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    assert!(h.query_by_label("Pick").is_none());
}

#[test]
fn toolbar_icon_buttons_have_accessible_names() {
    // Image-only buttons have no text, so a screen reader announces just "button" unless the
    // name is set explicitly. Tooltips are not names.
    let mut h = harness(egui::Theme::Dark);
    h.run();
    for name in [
        "Import card (Ctrl+I)",
        "Compare (C)",
        "Survey (V)",
        "Identify species",
        "Settings",
        "Shortcuts (F1)",
    ] {
        let by = egui_kittest::kittest::by().role(Role::Button).label(name);
        assert!(h.query(by).is_some(), "no button named {name:?}");
    }
}
