// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sorting by itself: a folder nobody culled, species looked over one by one, a wrong photo
//! given its own name, and all of it left and taken up again. With pretend models: bright photos
//! are surely a Magpie-Robin, dark ones are not sure.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use common::models::{Fake, from};
use common::scene::taken_at;
use common::{harness_with, pump, wait_ready};
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::app::finish::Step;
use imai_app::app::sorting::Sorting;
use imai_app::naming::Name;
use imai_app::session::Decision;

/// A burst of three bright photos, two bright ones by themselves, and a dark one.
fn folder(at: &Path, name: &str) -> PathBuf {
    let root = at.join(name);
    std::fs::create_dir_all(&root).unwrap();
    for (i, (ms, grey)) in [
        (0, 230),
        (100, 230),
        (200, 230),
        (30_000, 230),
        (60_000, 230),
        (90_000, 20),
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = taken_at(&imai_raw::fixtures::plain_jpeg(96, 96, [grey; 3]), ms);
        std::fs::write(root.join(format!("DSC_{:04}.JPG", i + 1)), bytes).unwrap();
    }
    root
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let all = std::fs::read_dir(root).unwrap().flatten();
    all.map(|e| {
        let m = e.metadata().unwrap().modified().unwrap();
        (e.path(), (std::fs::read(e.path()).unwrap(), m))
    })
    .collect()
}

/// The photos in the output, by folder.
fn sorted(out: &Path) -> BTreeMap<String, Vec<String>> {
    fn walk(at: &Path, root: &Path, all: &mut BTreeMap<String, Vec<String>>) {
        for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(&path, root, all);
            } else if path.extension().is_some_and(|x| x == "JPG") {
                let dir = path.parent().unwrap().strip_prefix(root).unwrap();
                let dir = dir.to_string_lossy().replace('\\', "/");
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                all.entry(dir).or_default().push(name);
            }
        }
    }
    let mut all = BTreeMap::new();
    walk(out, out, &mut all);
    for v in all.values_mut() {
        v.sort();
    }
    all
}

fn app(open: Option<&Path>, settings: &Path, home: &Path) -> Harness<'static, ImaiApp> {
    let models = from(&Arc::new(Fake::default()));
    let mut h = harness_with(egui::Theme::Dark, open, Some(settings), models);
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    h.step();
    h
}

fn two(h: &mut Harness<'_, ImaiApp>) {
    h.step();
    h.step();
}

fn at(h: &Harness<'_, ImaiApp>, s: Step) -> bool {
    h.state().finish_step() == Some(s) && !h.state().is_saving()
}

const ROBIN: &str = "Picks/Birds/Oriental Magpie-Robin";
const PITTA: &str = "Picks/Birds/Indian Pitta";

fn pitta() -> Name {
    Name {
        group: "birds".into(),
        common: "Indian Pitta".into(),
        scientific: "Genus indian pitta".into(),
        shared_name: false,
    }
}

#[test]
#[allow(clippy::too_many_lines)] // one shoot from beginning to end
fn a_folder_nobody_culled_is_sorted_looked_over_and_taken_up_again() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    assert!(
        h.query_by_label("Sort a folder…").is_some(),
        "on the start page"
    );

    h.state_mut().sort_folder(root.clone());
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label_contains("6 photos. They are copied");
    h.get_by_label("Where were they taken?");
    // Nothing is decided or written before the user says so.
    assert_eq!(h.state().viewer.as_ref().unwrap().decided(), (0, 0));
    assert!(std::fs::read_dir(&home).unwrap().next().is_none());
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    assert!(!h.state().is_notes_open(), "it was no cull");
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().scores_complete()
    });
    let v = h.state_mut().viewer.as_mut().unwrap();
    assert!(v.decisions().is_empty(), "no choice of the user's to learn");
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let out = out.path();
    let all = sorted(&out);
    assert_eq!(all[ROBIN].len(), 5, "{all:?}");
    assert_eq!(all["Picks/Birds/To name"], ["DSC_0006"]);

    // Later: Imai is closed and the keepers' own folder is chosen. It goes on there.
    h.get_by_label("Go on later").click();
    two(&mut h);
    h.state_mut().finish();
    drop(h);
    let mut h = app(None, settings.path(), &home);
    h.state_mut().sort_folder(out.join("Picks"));
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    assert_eq!(h.state().viewer.as_ref().unwrap().lib.root, root);
    assert_eq!(h.state_mut().sorting(), Some(Sorting::ToName(1)));
    h.get_by_label("Name the last one").click();
    two(&mut h);
    h.key_press(Key::Num1);
    h.step();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);

    // The species one by one. The second frame of the burst is something else.
    h.get_by_label("Look over each species").click();
    two(&mut h);
    assert!(h.state().is_reviewing());
    pump(&mut h, |h| {
        h.query_by_label_contains("Wrong name: DSC_0001.JPG")
            .is_some()
    });
    let kinds = h.state_mut().viewer.as_mut().unwrap().kinds();
    let named: Vec<(String, usize)> = kinds
        .iter()
        .map(|k| (k.name.common.clone(), k.frames.len()))
        .collect();
    let at_first = h.state().review_at().unwrap().0;
    assert_eq!(at_first, kinds[0].name.common, "{named:?}");
    // To the species with the burst.
    while h.state().review_at().unwrap().0 != "Oriental Magpie-Robin" {
        h.key_press(Key::ArrowDown);
        two(&mut h);
    }
    h.get_by_label("Wrong name: DSC_0002.JPG").click();
    two(&mut h);
    assert_eq!(h.state().review_at().unwrap().1, 1);
    h.get_by_label("Give 1 photo another name  (Enter)").click();
    two(&mut h);
    h.get_by_label("What is this?");
    h.state_mut().move_marked(Some(pitta()));
    two(&mut h);
    // The mouse culls nothing here, and no key decides anything.
    h.key_press(Key::X);
    two(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.decided(), (6, 6));
    while h.state().is_reviewing() {
        h.key_press(Key::Enter);
        two(&mut h);
    }
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    let all = sorted(&out);
    assert!(all[PITTA].contains(&"DSC_0002".to_owned()), "{all:?}");
    assert!(!all[ROBIN].contains(&"DSC_0002".to_owned()), "{all:?}");
    for stays in ["DSC_0001", "DSC_0003", "DSC_0004", "DSC_0005"] {
        assert!(all[ROBIN].contains(&stays.to_owned()), "{all:?}");
    }
    assert_eq!(h.state_mut().sorting(), Some(Sorting::Done));
    h.get_by_label("Finish").click();
    two(&mut h);
    assert_eq!(h.state().finish_step(), None);

    // Both parts of the burst are looked at again and learned from, each by its own name.
    pump(&mut h, |h| {
        !h.state().viewer.as_ref().unwrap().names.is_running()
    });
    two(&mut h);
    h.state_mut().finish();
    let learned = std::fs::read_to_string(settings.path().join("learned/learned.json")).unwrap();
    assert!(learned.contains("Indian Pitta") && learned.contains("Oriental Magpie-Robin"));
    // What was sorted stays so when it is opened again.
    drop(h);
    let mut h = app(Some(&root), settings.path(), &home);
    wait_ready(&mut h);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    assert_eq!(h.state_mut().sorting(), Some(Sorting::Done));
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before, "the folder itself was only read");
}

#[test]
fn a_wrong_photo_can_be_left_to_name_and_the_rest_of_its_burst_keeps_its_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().sort_folder(root);
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.get_by_label("Look over the species first").click();
    two(&mut h);
    h.state_mut().mark_wrong(1);
    h.state_mut().move_marked(None);
    two(&mut h);
    h.key_press(Key::Enter);
    two(&mut h);
    assert!(!h.state().is_reviewing());
    pump(&mut h, |h| at(h, Step::Sorted));
    // Two are left to name, not the whole burst.
    assert_eq!(h.state_mut().sorting(), Some(Sorting::ToName(2)));
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let all = sorted(&out.path());
    assert_eq!(
        all["Picks/Birds/To name"],
        ["DSC_0002", "DSC_0006"],
        "{all:?}"
    );
    // Named again, Imai is as sure of it as before. The user said no: it stays with them.
    let ctx = h.ctx.clone();
    h.state_mut().name_picks(&ctx, true);
    pump(&mut h, |h| {
        !h.state().viewer.as_ref().unwrap().names.is_running()
    });
    assert_eq!(h.state_mut().sorting(), Some(Sorting::ToName(2)));
    // It gets a name of its own like any other.
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(1);
    v.confirm_name(pitta());
    let name = |v: &imai_app::viewer::Viewer, i: usize| {
        let id = imai_app::session::photo_id(&v.lib.photos[i]);
        v.names
            .get(&id)
            .and_then(|e| e.name())
            .map(|n| n.common.clone())
    };
    assert_eq!(name(v, 1).as_deref(), Some("Indian Pitta"));
    assert_eq!(name(v, 0).as_deref(), Some("Oriental Magpie-Robin"));
    assert_eq!(name(v, 2).as_deref(), Some("Oriental Magpie-Robin"));
    h.state_mut().finish();
}

#[test]
fn only_the_keepers_of_a_culled_shoot_are_sorted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(Some(&root), settings.path(), &home);
    wait_ready(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    for (i, d) in [
        (0, Decision::Pick),
        (1, Decision::Reject),
        (3, Decision::Pick),
    ] {
        v.go(i);
        v.decide(Some(d), false);
    }
    two(&mut h);
    h.state_mut().sort_folder(root);
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Stop here");
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    h.state_mut().wait_writes(Duration::from_secs(20));
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let all = sorted(&out.path());
    assert_eq!(all[ROBIN], ["DSC_0001", "DSC_0004"], "{all:?}");
    assert_eq!(all.len(), 1);
    assert_eq!(h.state().viewer.as_ref().unwrap().decided(), (2, 3));
    h.state_mut().finish();
}

#[test]
fn sorting_goes_on_whatever_stopped_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    // Closed in the middle of naming: nothing is lost, and it begins again where it was.
    let fake = Arc::new(Fake::default());
    fake.hold.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut h = harness_with(egui::Theme::Dark, None, Some(settings.path()), from(&fake));
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    h.state_mut().sort_folder(root.clone());
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Naming));
    two(&mut h);
    h.key_press(Key::Escape);
    two(&mut h);
    assert!(!h.state().names_open());
    assert!(h.query_by_label_contains("Naming 0 of").is_some(), "seen");
    fake.hold.store(false, std::sync::atomic::Ordering::SeqCst);
    h.state_mut().finish();
    drop(h);

    // The drive with the keepers is away: names are kept and nothing is made up.
    let away = tmp.path().join("Away");
    std::fs::rename(&home, &away).unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().sort_folder(root.clone());
    pump(&mut h, |h| h.state().finish_step().is_some());
    two(&mut h);
    if at(&h, Step::Ask) {
        h.get_by_label("Start sorting").click();
        pump(&mut h, |h| {
            !h.state().is_saving() && h.state().finish_step() != Some(Step::Naming)
        });
    }
    assert!(!home.exists());
    h.state_mut().finish();
    drop(h);
    std::fs::rename(&away, &home).unwrap();

    // It is back: from the menu, to the end.
    let mut h = app(Some(&root), settings.path(), &home);
    wait_ready(&mut h);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    let ctx = h.ctx.clone();
    h.state_mut().sort_keepers(&ctx);
    two(&mut h);
    if at(&h, Step::Ask) {
        h.get_by_label("Start sorting").click();
    }
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.state_mut().wait_writes(Duration::from_secs(20));
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let all = sorted(&out.path());
    assert_eq!(all[ROBIN].len(), 5, "{all:?}");
    assert_eq!(all.values().map(Vec::len).sum::<usize>(), 6, "each once");
    // Esc leaves; the status bar leads back.
    h.key_press(Key::Escape);
    two(&mut h);
    assert_eq!(h.state().finish_step(), None);
    h.get_by_label("Resume sorting: 1 to name").click();
    two(&mut h);
    assert!(at(&h, Step::Sorted));
    h.state_mut().finish();
}

#[test]
fn a_double_click_enlarges_a_photo_and_does_not_call_it_wrong() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().sort_folder(root);
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.get_by_label("Look over the species first").click();
    two(&mut h);
    let tile = "Wrong name: DSC_0001.JPG";
    pump(&mut h, |h| h.query_by_label(tile).is_some());
    let on = h.get_by_label(tile).rect().center();
    // Frames are far apart here.
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 1.0);
    for _ in 0..8 {
        h.step();
    }
    h.hover_at(on);
    h.step();
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton {
            pos: on,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    two(&mut h);
    assert!(
        h.query_by_label("Back to all  (right-click or Space)")
            .is_some(),
        "large"
    );
    assert_eq!(h.state().review_at().unwrap().1, 0, "not marked as wrong");
    h.state_mut().finish();
}

#[test]
fn a_save_stopped_while_sorting_names_nothing_later() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Rann");
    std::fs::create_dir(&root).unwrap();
    for i in 0..400u32 {
        let bytes = taken_at(
            &imai_raw::fixtures::plain_jpeg(96, 96, [230; 3]),
            i * 10_000,
        );
        std::fs::write(root.join(format!("DSC_{i:04}.JPG")), bytes).unwrap();
    }
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().settings.notes_when_done = false;
    h.state_mut().sort_folder(root);
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| h.state().finish_step() == Some(Step::Saving));
    h.state().viewer.as_ref().unwrap().cull.stop_save();
    pump(&mut h, |h| !h.state().is_saving());
    h.key_press(Key::Escape);
    pump(&mut h, |h| h.state().finish_step().is_none());
    // Only a save is asked for now.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::S);
    pump(&mut h, |h| h.state().is_saving());
    pump(&mut h, |h| !h.state().is_saving());
    for _ in 0..20 {
        h.step();
        assert_ne!(h.state().finish_step(), Some(Step::Naming));
        assert!(!h.state().viewer.as_ref().unwrap().names.is_running());
    }
    h.state_mut().finish();
}

#[test]
fn a_photo_no_longer_picked_leaves_the_output_even_after_a_stopped_save() {
    use imai_app::session::{Cull, Pointer, SaveMode, key};
    use imai_cull::book::Edit;
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let out = tmp.path().join("Out");
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(Some(&root), settings.path(), tmp.path());
    wait_ready(&mut h);
    let photos = h.state().viewer.as_ref().unwrap().lib.photos.clone();
    let wait = Duration::from_mins(1);
    let mut c = Cull::new(Pointer::parse(&root, None), SaveMode::Batch, false);
    c.attach(&root, &out, false, Arc::new(|| ())).unwrap();
    c.wait_idle_for(&photos, wait);
    let decide = |c: &mut Cull, d| {
        let all = photos.iter().map(|p| (key(p), Edit::Decide(d))).collect();
        c.apply(all, &photos);
    };
    let count = || sorted(&out).values().map(Vec::len).sum::<usize>();
    let save = |c: &mut Cull| {
        c.save_all(&photos, false);
        c.wait_idle(wait);
    };
    decide(&mut c, Some(Decision::Pick));
    save(&mut c);
    assert_eq!(count(), 6);
    decide(&mut c, None);
    save(&mut c);
    assert_eq!(count(), 0, "none is picked now");
    // The same when the save that would take them out is stopped.
    decide(&mut c, Some(Decision::Pick));
    save(&mut c);
    decide(&mut c, None);
    c.save_all(&photos, false);
    c.stop_save();
    c.wait_idle(wait);
    save(&mut c);
    assert_eq!(count(), 0, "the save was stopped, then done");
    h.state_mut().finish();
}

#[test]
fn a_photo_picked_again_after_sorting_goes_to_its_folder_too() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().sort_folder(root);
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.get_by_label("Go on later").click();
    two(&mut h);
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let out = out.path();
    assert_eq!(sorted(&out)[ROBIN].len(), 5);
    // Everything taken back, then kept again after all.
    let press = |h: &mut Harness<'_, ImaiApp>, k| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, k);
        two(h);
        h.state_mut().wait_writes(Duration::from_mins(1));
    };
    press(&mut h, Key::Z);
    assert!(sorted(&out).is_empty(), "{:?}", sorted(&out));
    press(&mut h, Key::Y);
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::N);
    two(&mut h);
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    let all = sorted(&out);
    assert_eq!(all.get(ROBIN).map(Vec::len), Some(5), "{all:?}");
    h.state_mut().finish();
}

#[test]
fn naming_stopped_half_way_goes_on_by_itself_with_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().settings.notes_when_done = false;
    h.state_mut().sort_folder(root);
    pump(&mut h, |h| at(h, Step::Ask));
    // As it was closed after the first moment.
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.keep_everything();
    let first = v.name_rows()[0].ids.clone();
    v.names
        .confirm(&first, imai_app::naming::Name::typed("Tree frog"));
    h.key_press(Key::Escape);
    two(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().sort_keepers(&ctx);
    // Nothing is asked: to the end, and only then what Imai could not tell.
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.state_mut().wait_writes(Duration::from_mins(1));
    assert!(h.query_by_label("Name the last one").is_some());
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let all = sorted(&out.path());
    assert_eq!(all["Picks/Others/Tree frog"].len(), 3, "{all:?}");
    assert_eq!(all[ROBIN].len(), 2, "{all:?}");
    assert_eq!(all["Picks/Birds/To name"].len(), 1, "{all:?}");
    h.state_mut().finish();
}

/// The folders in `Picks`, and any folder anywhere under it with nothing in it.
fn folders_in(picks: &Path) -> (Vec<String>, Vec<PathBuf>) {
    fn empties(at: &Path, all: &mut Vec<PathBuf>) {
        let inside: Vec<_> = std::fs::read_dir(at).unwrap().flatten().collect();
        if inside.is_empty() {
            all.push(at.to_path_buf());
        }
        for e in inside.iter().filter(|e| e.path().is_dir()) {
            empties(&e.path(), all);
        }
    }
    let mut top: Vec<String> = std::fs::read_dir(picks)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    top.sort();
    let mut none = Vec::new();
    empties(picks, &mut none);
    (top, none)
}

#[test]
fn a_sorted_shoot_has_three_folders_and_the_last_page_says_what_is_in_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Mara");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().sort_folder(root.clone());
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.get_by_label("Birds: 6 photos, 1 species, 1 to name");
    h.get_by_label("Mammals: none");
    h.get_by_label("Others: none");
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let picks = out.path().join("Picks");
    assert_eq!(folders_in(&picks), (vec!["Birds".to_owned()], vec![]));
    // One is a lion, and what could not be told is a frog.
    let lion = Name {
        group: "mammals".into(),
        common: "Lion".into(),
        scientific: "Panthera leo".into(),
        shared_name: false,
    };
    let v = h.state_mut().viewer.as_mut().unwrap();
    let rows = v.name_rows();
    let first = rows[0].ids.clone();
    let left = v.unnamed_rows()[0];
    let last = rows[left].ids.clone();
    v.names.confirm(&first, Some(lion));
    v.names.confirm(&last, Name::typed("Tree frog"));
    assert!(v.sort_named());
    pump(&mut h, |h| !h.state().is_saving());
    h.state_mut().wait_writes(Duration::from_mins(1));
    two(&mut h);
    h.key_press(Key::Escape);
    two(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().sort_keepers(&ctx);
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.get_by_label("Mammals: 3 photos, 1 species");
    h.get_by_label("Others: 1 photo");
    let three = ["Birds", "Mammals", "Others"].map(str::to_owned).to_vec();
    assert_eq!(folders_in(&picks), (three, vec![]));
    let all = sorted(&out.path());
    assert_eq!(all["Picks/Mammals/Lion"].len(), 3, "{all:?}");
    assert_eq!(all["Picks/Others/Tree frog"].len(), 1, "{all:?}");
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before);
}

#[test]
fn picks_after_sorting_are_filed_with_their_species_and_shown_as_new() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(Some(&root), settings.path(), &home);
    h.state_mut().settings.finish_by_itself = false;
    wait_ready(&mut h);
    let decide = |h: &mut Harness<'_, ImaiApp>, picks: &[usize]| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        for i in 0..v.len() {
            let want = if picks.contains(&i) {
                Decision::Pick
            } else {
                Decision::Reject
            };
            v.go(i);
            if v.cull.decision(&v.lib.photos[i]) != Some(want) {
                v.decide(Some(want), false);
            }
        }
        two(h);
    };
    decide(&mut h, &[0, 1]);
    let next = |h: &mut Harness<'_, ImaiApp>| h.state_mut().what_is_next().map(|n| n.0);
    assert_eq!(next(&mut h).unwrap(), "Every photo is decided: 2 keepers");
    h.get_by_label("1  Field Notes");
    h.get_by_label("2  Sort the keepers").click();
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    assert!(h.query_by_label_contains("New: ").is_none(), "all of it is");
    h.get_by_label("Accept all as they are").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.get_by_label("Finish").click();
    two(&mut h);
    assert_eq!(next(&mut h), None, "done");
    // Back in the filmstrip: another of the burst, one of the same species elsewhere, and one
    // Imai cannot tell.
    decide(&mut h, &[0, 1, 2, 4, 5]);
    assert_eq!(next(&mut h).unwrap(), "3 new picks since you sorted");
    h.get_by_label("1  Field Notes").click();
    two(&mut h);
    h.get_by_label("3 new picks since you sorted");
    h.get_by_label("DSC_0003.JPG");
    // Until each is looked at: the page grows while they come in.
    pump(&mut h, |h| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        !v.notes.is_running() && v.notes_jobs().0.is_empty()
    });
    two(&mut h);
    h.get_by_label("Sort the new picks").click();
    // The place is known: nothing is asked.
    pump(&mut h, |h| at(h, Step::Sorted) && !h.state().is_saving());
    pump(&mut h, |h| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.new_picks().is_empty()
    });
    h.state_mut().wait_writes(Duration::from_mins(1));
    two(&mut h);
    h.get_by_label("New: 2 Oriental Magpie-Robin, 1 to name");
    let out = std::fs::read_dir(&home).unwrap().next().unwrap().unwrap();
    let all = sorted(&out.path());
    assert_eq!(all[ROBIN].len(), 4, "{all:?}");
    assert_eq!(all["Picks/Birds/To name"].len(), 1, "{all:?}");
    assert_eq!(all.len(), 2, "{all:?}");
    // The new ones come first, and only they are still to be looked over.
    h.get_by_label("Look over the species first").click();
    two(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    let kinds = v.kinds();
    assert_eq!((kinds[0].new, kinds[0].reviewed), (2, 2));
    assert_eq!(kinds[0].frames, [2, 4, 0, 1]);
    assert!(!kinds[0].is_all_new());
    h.state_mut().finish();
    drop(h);
    // Still new the next time, and nothing is left to do for them.
    let mut h = app(Some(&root), settings.path(), &home);
    wait_ready(&mut h);
    two(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    assert_eq!(v.kinds()[0].new, 2);
    assert_eq!(v.new_picks(), Vec::<usize>::new());
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before);
}

#[test]
fn the_right_button_enlarges_a_photo_and_brings_all_of_them_back() {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "Rann");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), &home);
    h.state_mut().sort_folder(root);
    pump(&mut h, |h| at(h, Step::Ask));
    two(&mut h);
    h.get_by_label("Start sorting").click();
    pump(&mut h, |h| at(h, Step::Sorted));
    two(&mut h);
    h.get_by_label("Look over the species first").click();
    two(&mut h);
    let tile = "Wrong name: DSC_0002.JPG";
    let back = "Back to all  (right-click or Space)";
    pump(&mut h, |h| h.query_by_label(tile).is_some());
    let on = h.get_by_label(tile).rect().center();
    let right = |h: &mut Harness<'_, ImaiApp>| {
        h.hover_at(on);
        h.step();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: on,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
        two(h);
    };
    for _ in 0..3 {
        right(&mut h);
        assert!(h.query_by_label(back).is_some(), "large");
        assert!(h.query_by_label(tile).is_none());
        // The photo has to be there to be clicked.
        pump(&mut h, |h| {
            let v = h.state_mut().viewer.as_mut().unwrap();
            v.current_screen_ready()
        });
        two(&mut h);
        right(&mut h);
        assert!(h.query_by_label(back).is_none());
        assert!(h.query_by_label(tile).is_some(), "all of them again");
    }
    assert_eq!(h.state().review_at().unwrap().1, 0, "none is called wrong");
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.decision(&v.lib.photos[1]), Some(Decision::Pick));
    h.state_mut().finish();
}
