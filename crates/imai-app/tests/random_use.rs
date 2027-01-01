// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Someone leaning on the keyboard: hundreds of random keys and buttons, in an order nobody
//! would think of, while photos are copied, named, sorted and measured. Whatever happens, the
//! card is untouched, the output holds exactly the picks, and reopening finds the same marks.
//! `IMAI_SEED` tries another order; `IMAI_STEPS` more of them.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::many_single_char_names,
    clippy::print_stdout,
    clippy::too_many_lines,
    clippy::unnecessary_debug_formatting,
    missing_docs
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use common::models::{Fake, from};
use common::{harness_with, make_folder, pump, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use imai_app::ImaiApp;
use imai_app::session::Decision;

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let (mut out, mut stack) = (BTreeMap::new(), vec![root.to_path_buf()]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let m = std::fs::metadata(&p).unwrap().modified().unwrap();
                out.insert(p.clone(), (std::fs::read(&p).unwrap(), m));
            }
        }
    }
    out
}

/// Every photo's name and decision, rating and label.
fn marks(h: &Harness<'_, ImaiApp>) -> BTreeMap<String, String> {
    let v = h.state().viewer.as_ref().unwrap();
    let all = v.lib.photos.iter();
    all.map(|p| (p.name.clone(), format!("{:?}", v.cull.marks(p))))
        .collect()
}

fn choose_output(h: &mut Harness<'_, ImaiApp>, out: &Path) {
    h.key_press(Key::P);
    h.step();
    h.step();
    h.get_by_role(Role::TextInput).click();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    h.get_by_role(Role::TextInput)
        .type_text(&out.to_string_lossy());
    h.step();
    h.key_press(Key::Enter);
    h.step();
    h.step();
    h.get_by_role_and_label(Role::Button, "Save here").click();
    pump(h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
}

const PLAIN: [Key; 50] = [
    Key::T,
    Key::T,
    Key::W,
    Key::W,
    Key::Backspace,
    Key::ArrowUp,
    Key::ArrowRight,
    Key::ArrowLeft,
    Key::X,
    Key::D,
    Key::Space,
    Key::ArrowDown,
    Key::P,
    Key::P,
    Key::P,
    Key::X,
    Key::X,
    Key::U,
    Key::K,
    Key::J,
    Key::C,
    Key::V,
    Key::B,
    Key::N,
    Key::R,
    Key::Z,
    Key::A,
    Key::F,
    Key::E,
    Key::H,
    Key::L,
    Key::S,
    Key::I,
    Key::G,
    Key::PageDown,
    Key::PageDown,
    Key::PageUp,
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num6,
    Key::Num8,
    Key::ArrowRight,
    Key::ArrowRight,
    Key::ArrowLeft,
    Key::Home,
    Key::End,
    Key::Enter,
    Key::Escape,
];
/// With Ctrl. Not the ones that open a folder chooser or another program.
const COMMAND: [Key; 14] = [
    Key::K,
    Key::K,
    Key::K,
    Key::Z,
    Key::Z,
    Key::Y,
    Key::L,
    Key::T,
    Key::N,
    Key::F,
    Key::Num1,
    Key::Num0,
    Key::Plus,
    Key::Comma,
];
const SHIFT: [Key; 4] = [Key::C, Key::P, Key::X, Key::H];
/// The steps of sorting: when one of these is there it is pressed more often than not.
const SORTING: [&str; 16] = [
    "Start sorting",
    "Stop here",
    "Name the",
    "Look over",
    "Look over",
    "Accept all as they are",
    "Change the place",
    "Try again",
    "Go on later",
    "All Or",
    "Give ",
    "I do not know",
    "Magpie",
    "Back to all",
    "Close  (Esc)",
    "Finish",
];
/// Buttons pressed when they are there.
const BUTTONS: [&str; 15] = [
    "Keep it",
    "Suggested keeper",
    "Next: photo",
    "Before: photo",
    "Photo ",
    "Back",
    "None  (X)",
    "Pick and reject",
    "Name my picks",
    "Name my picks",
    "Confirm the",
    "Sort",
    "Undo sorting",
    "Stop",
    "Go on",
];

/// The first nine also outside the review.
const REVIEW: [Key; 16] = [
    Key::ArrowDown,
    Key::ArrowUp,
    Key::Space,
    Key::T,
    Key::D,
    Key::I,
    Key::F,
    Key::PageDown,
    Key::Escape,
    Key::Enter,
    Key::Enter,
    Key::P,
    Key::X,
    Key::K,
    Key::U,
    Key::ArrowDown,
];

fn button<'a>(h: &'a Harness<'_, ImaiApp>, b: &'a str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_label_contains(b).find(|n| {
        let n = n.accesskit_node();
        n.role() == Role::Button && !n.is_disabled() && n.label().is_some_and(|l| l.starts_with(b))
    })
}

#[test]
fn random_use_never_harms_the_card_or_loses_a_pick() {
    play(false);
}

#[test]
fn random_sorting_never_harms_the_card_or_loses_a_photo() {
    play(true);
}

/// The same folder as a card in a reader: pulled out and put back in the middle of anything, its
/// window opened and closed, the choice of files changed, opened again. Nothing on it is ever
/// different, nothing is decided by itself, and in the end every keeper is there once.
#[test]
fn random_use_of_a_card_never_harms_it_or_loses_a_pick() {
    use imai_app::settings::Files;
    let number = |name: &str, usual: u64| std::env::var(name).map_or(usual, |s| s.parse().unwrap());
    let (seed, steps) = (number("IMAI_SEED", 1), number("IMAI_STEPS", 400));
    let f = make_folder(24);
    for i in 0..12u32 {
        let jpeg = common::scene::photo("sharp", i / 4 + 1);
        let at = i / 4 * 10_000 + i % 4 * 100;
        let jpeg = common::scene::taken_at(&jpeg, at);
        std::fs::write(f.root.join(format!("SHOT_{i:04}.JPG")), jpeg).unwrap();
    }
    let tmp = tempfile::tempdir().unwrap();
    let (top, away) = (tmp.path().join("card"), tmp.path().join("away"));
    std::fs::create_dir_all(top.join("DCIM/100NZ8__")).unwrap();
    for e in std::fs::read_dir(&f.root).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), top.join("DCIM/100NZ8__").join(e.file_name())).unwrap();
    }
    let card = snapshot(&top);
    let (settings, out) = (tmp.path().join("settings"), tmp.path().join("Keepers"));
    std::fs::create_dir_all(&out).unwrap();
    let models = from(&Arc::new(Fake::default()));
    let mut h = harness_with(egui::Theme::Dark, None, Some(&settings), models);
    h.state_mut().is_card = |p| p.ancestors().any(|a| a.ends_with("card"));
    h.state_mut().settings.keepers_home = Some(out.to_string_lossy().into_owned());
    h.state_mut().settings.finish_by_itself = false;
    h.state_mut().open_from_card(top.clone());
    wait_ready(&mut h);

    let mut s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut roll = |n: usize| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        usize::try_from((s >> 16) % n as u64).unwrap()
    };
    let (mut did, mut is_in) = (Vec::new(), true);
    for _ in 0..steps {
        match roll(40) {
            0 => {
                let (from, to) = if is_in { (&top, &away) } else { (&away, &top) };
                common::rename(from, to);
                is_in = !is_in;
                did.push(if is_in { "[in]" } else { "[out]" }.to_owned());
                let card = is_in.then(|| top.clone());
                h.state_mut().card_found(card);
            }
            1 if is_in => {
                did.push("[window]".into());
                h.state_mut().cull_from_card();
            }
            2 => {
                let files = ["RAW, keep RAW", "RAW, keep RAW and JPEG", "JPEG, keep JPEG"];
                let n = h.query_all_by_role(Role::RadioButton);
                let all: Vec<_> = n
                    .filter(|n| {
                        let l = n.accesskit_node().label().unwrap_or_default();
                        files.iter().any(|f| l == format!("Cull {f}"))
                    })
                    .collect();
                if !all.is_empty() {
                    did.push("[files]".into());
                    all[roll(all.len())].click_accesskit();
                }
            }
            3 | 4 => {
                for b in ["Start culling from the card", "Cancel", "OK"] {
                    if let Some(n) = button(&h, b)
                        && roll(2) == 0
                    {
                        did.push(format!("[{b}]"));
                        n.click_accesskit();
                        break;
                    }
                }
            }
            _ => {
                let k = PLAIN[roll(PLAIN.len())];
                // Not a folder chooser, and not out of the folder.
                did.push(format!("{k:?}"));
                h.key_press(k);
            }
        }
        h.step();
        if roll(3) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    let tail = did.join(" ");
    if !is_in {
        common::rename(&away, &top);
    }
    // To the end: the card in, and read as RAW.
    for _ in 0..6 {
        h.key_press(Key::Escape);
        h.run_steps(2);
    }
    pump(&mut h, |h| !h.state().is_opening());
    h.state_mut().settings.set_files(Files::Raw);
    h.state_mut().open_from_card(top.clone());
    wait_ready(&mut h);
    pump(&mut h, |h| {
        let c = &h.state().viewer.as_ref().unwrap().cull;
        !c.is_attaching()
    });
    // At least one, so that there is a folder.
    h.state_mut().viewer.as_mut().unwrap().go(0);
    h.key_press(Key::P);
    h.run_steps(3);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(3);
    h.state_mut().wait_writes(std::time::Duration::from_mins(1));
    let picks: BTreeSet<String> = {
        let v = h.state().viewer.as_ref().unwrap();
        let picked = |p: &&_| v.cull.decision(p) == Some(Decision::Pick);
        let all = v.lib.photos.iter().filter(picked);
        all.map(|p| p.name.clone()).collect()
    };
    let shown: BTreeSet<String> = {
        let v = h.state().viewer.as_ref().unwrap();
        v.lib.photos.iter().map(|p| p.name.clone()).collect()
    };
    h.state_mut().finish();
    drop(h);
    assert_eq!(snapshot(&top), card, "seed {seed}: {tail}");
    let made = std::fs::read_dir(&out).unwrap().count();
    assert_eq!(made, 1, "seed {seed}: one card, one folder\n{tail}");
    let wrote = snapshot(&out);
    let there: Vec<String> = wrote
        .keys()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    for name in &shown {
        let n = there.iter().filter(|t| *t == name).count();
        let want = usize::from(picks.contains(name));
        assert_eq!(n, want, "seed {seed}, {name}: {there:?}\n{tail}");
    }
}

/// With `sort`, a folder that is only to be sorted, and most of the clicks go there.
fn play(sort: bool) {
    let number = |name: &str, usual: u64| std::env::var(name).map_or(usual, |s| s.parse().unwrap());
    let (seed, steps) = (number("IMAI_SEED", 1), number("IMAI_STEPS", 500));
    let f = make_folder(24);
    for i in 0..10u8 {
        let grey = if i % 2 == 0 { 230 } else { 20 };
        std::fs::write(
            f.root.join(format!("BIRD_{i:04}.JPG")),
            imai_raw::fixtures::plain_jpeg(96, 96, [grey, grey, grey.saturating_add(i)]),
        )
        .unwrap();
    }
    // Some with detail to score, in bursts, for Autopick.
    for i in 0..12u32 {
        let spoil = ["sharp", "soft", "sharp", "smeared"][i as usize % 4];
        let jpeg = common::scene::photo(spoil, i / 4 + 1);
        let at = i / 4 * 10_000 + i % 4 * 100;
        std::fs::write(
            f.root.join(format!("SHOT_{i:04}.JPG")),
            common::scene::taken_at(&jpeg, at),
        )
        .unwrap();
    }
    let card = snapshot(&f.root);
    // Two of the bursts have a frame to suggest.
    let known: Vec<_> = [0.6, 0.0, 0.7, 0.0, 0.0, 0.55, 0.0, 0.0]
        .into_iter()
        .enumerate()
        .map(|(i, eye)| (f.root.join(format!("SHOT_{i:04}.JPG")), eye))
        .collect();
    let tmp = tempfile::tempdir().unwrap();
    let (settings, out) = (tmp.path().join("settings"), tmp.path().join("Culled"));
    std::fs::create_dir_all(&out).unwrap();
    common::models::known_before(&settings, &f.root, &known);
    let models = || from(&Arc::new(Fake::default()));
    let mut h = harness_with(egui::Theme::Dark, Some(&f.root), Some(&settings), models());
    h.state_mut().settings.autopick = true;
    h.state_mut().settings.suggest_keepers = Some(true);
    wait_ready(&mut h);
    choose_output(&mut h, &out);

    let mut s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut roll = |n: usize| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        usize::try_from((s >> 16) % n as u64).unwrap()
    };
    let (mut did, mut looked) = (Vec::new(), 0);
    if sort {
        // Undecided again, so all of it is to be sorted.
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.step();
        h.state_mut().sort_folder(f.root.clone());
    }
    for _ in 0..steps {
        if sort && h.state().finish_step().is_none() && roll(4) == 0 {
            // On with sorting, or from the beginning once everything was undone.
            did.push("[sort]".into());
            if h.state().viewer.as_ref().is_some_and(|v| v.decided().1 > 0) {
                h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::N);
            } else {
                h.state_mut().sort_folder(f.root.clone());
            }
            h.step();
        }
        let reviewing = h.state().is_reviewing().then(|| marks(&h));
        if roll(if sort { 2 } else { 6 }) == 0 {
            // A photo in the review or the face grid, or a step of sorting.
            let tiles: Vec<_> = h
                .query_all_by_role(Role::CheckBox)
                .filter(|n| {
                    let l = n.accesskit_node().label().unwrap_or_default();
                    l.starts_with("Wrong name: ") || l.contains("eep")
                })
                .collect();
            let there: Vec<&str> = SORTING
                .into_iter()
                .filter(|b| button(&h, b).is_some())
                .collect();
            if !tiles.is_empty() && (there.is_empty() || roll(2) == 0) {
                tiles[roll(tiles.len())].click_accesskit();
                did.push("[tile]".into());
            } else if !there.is_empty() {
                let mut b = there[roll(there.len())];
                // The step that is asked for, not the toolbar beside it; and seldom out again.
                let asked = ["Start sorting", "Look over", "Give ", "Magpie"];
                if roll(4) != 0
                    && let Some(a) = asked.into_iter().find(|a| there.contains(a))
                {
                    b = a;
                }
                button(&h, b).unwrap().click_accesskit();
                did.push(format!("[{b}]"));
            }
            h.step();
        }
        // Sorting: mostly the review's own keys. The deciding ones only there, where they must do
        // nothing; elsewhere they would soon leave nothing to sort.
        if sort && roll(8) != 0 {
            let n = if h.state().is_reviewing() {
                REVIEW.len()
            } else {
                9
            };
            let k = REVIEW[roll(n)];
            did.push(format!("{k:?}"));
            h.key_press(k);
            h.step();
            if let Some(before) = reviewing.filter(|_| h.state().is_reviewing()) {
                assert_eq!(
                    marks(&h),
                    before,
                    "seed {seed}: decided while looking species over"
                );
                looked += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            continue;
        }
        match roll(if sort { 1 } else { 20 }) {
            _ if sort => {
                // Undo and redo among it.
                let k = [Key::Z, Key::Y, Key::Y, Key::N, Key::Comma][roll(5)];
                did.push(format!("Ctrl+{k:?}"));
                h.key_press_modifiers(Modifiers::COMMAND, k);
            }
            0..14 => {
                let k = PLAIN[roll(PLAIN.len())];
                did.push(format!("{k:?}"));
                h.key_press(k);
            }
            14..17 => {
                let k = COMMAND[roll(COMMAND.len())];
                did.push(format!("Ctrl+{k:?}"));
                h.key_press_modifiers(Modifiers::COMMAND, k);
            }
            17 => {
                let k = SHIFT[roll(SHIFT.len())];
                did.push(format!("Shift+{k:?}"));
                h.key_press_modifiers(Modifiers::SHIFT, k);
            }
            _ => {
                let mut b = BUTTONS[roll(BUTTONS.len())];
                // Its window is seldom open: then its button is usually pressed.
                if h.query_by_label("Pick and reject").is_some() {
                    b = "Pick and reject";
                }
                if let Some(n) = h.query_all_by_label_contains(b).find(|n| {
                    n.accesskit_node().role() == Role::Button
                        && n.accesskit_node().label().is_some_and(|l| l.starts_with(b))
                }) && !n.accesskit_node().is_disabled()
                {
                    did.push(format!("[{b}]"));
                    n.click_accesskit();
                }
            }
        }
        h.step();
        if h.state().picker_purpose().is_some() {
            h.key_press(Key::Escape);
            h.step();
        }
        if let Some(before) = reviewing.filter(|_| h.state().is_reviewing()) {
            assert_eq!(
                marks(&h),
                before,
                "seed {seed}: decided while looking species over"
            );
        }
        // Sometimes the workers get a moment, sometimes not.
        if roll(4) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }
    let tail = did.join(" ");
    let pressed: BTreeSet<&String> = did.iter().filter(|d| d.starts_with('[')).collect();
    println!("seed {seed}: {pressed:?}, {looked} keys in the review");
    let before = marks(&h);
    let picks: BTreeSet<String> = {
        let v = h.state().viewer.as_ref().unwrap();
        let picked = |p: &&_| v.cull.decision(p) == Some(Decision::Pick);
        let all = v.lib.photos.iter().filter(picked);
        all.map(|p| p.name.clone()).collect()
    };
    let kept_in = h.state().viewer.as_ref().unwrap().cull.output();
    let kept_in = kept_in.map_or_else(|| out.clone(), Path::to_path_buf);
    h.state_mut().finish();
    // Where Imai believes each copy is.
    let folders = h.state().viewer.as_ref().unwrap().cull.folders.clone();
    drop(h);
    assert_eq!(snapshot(&f.root), card, "seed {seed}: {tail}");

    let wrote = snapshot(&out);
    let deep = wrote.keys().filter(|p| {
        p.strip_prefix(&kept_in)
            .is_ok_and(|p| p.components().count() > 2)
    });
    println!(
        "{} picks, {} files in species folders",
        picks.len(),
        deep.count()
    );
    let there: Vec<String> = wrote
        .keys()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    for name in before.keys() {
        let n = there.iter().filter(|t| *t == name).count();
        assert_eq!(
            n,
            usize::from(picks.contains(name)),
            "seed {seed}, {name}: {there:?}\n{tail}"
        );
    }
    // Folders that sorting emptied are gone, and what is sorted is in one of the three.
    let mut stack = vec![kept_in.join("Picks")];
    while let Some(d) = stack.pop() {
        let inside: Vec<_> = std::fs::read_dir(&d)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        let top = d.ends_with("Picks");
        assert!(
            top || !inside.is_empty(),
            "seed {seed}: {} is empty",
            d.display()
        );
        stack.extend(
            inside
                .iter()
                .map(std::fs::DirEntry::path)
                .filter(|p| p.is_dir()),
        );
    }
    for folder in folders.values() {
        let kind = folder.split('/').next().unwrap();
        assert!(
            ["Birds", "Mammals", "Others"].contains(&kind),
            "seed {seed}: {folder}"
        );
    }
    for (id, folder) in &folders {
        let name = id.split('|').next().unwrap();
        if picks.contains(name) {
            let at = kept_in.join("Picks").join(folder).join(name);
            let there: Vec<_> = wrote.keys().filter(|p| p.ends_with(name)).collect();
            assert!(
                at.is_file(),
                "seed {seed}: {name} is not in {folder} but {there:?}\n{tail}"
            );
        }
    }
    for (p, (bytes, _)) in &wrote {
        let name = p.file_name().unwrap();
        assert!(!name.to_string_lossy().contains(".tmp"), "{p:?}");
        if let Some((original, _)) = card.get(&f.root.join(name)) {
            assert_eq!(bytes, original, "seed {seed}: {p:?}");
        }
    }

    let mut h = harness_with(egui::Theme::Dark, Some(&f.root), Some(&settings), models());
    wait_ready(&mut h);
    pump(&mut h, |h| marks(h) == before);
    h.state_mut().finish();
    assert_eq!(snapshot(&f.root), card);
}
