// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A very large shoot from beginning to end, and a keepers folder that runs full or goes away.
//! `IMAI_PHOTOS` sets how many, `IMAI_SMALL_DISK` a folder on a small disk of its own.

#![allow(
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::many_single_char_names
)]
#![allow(clippy::print_stdout, clippy::too_many_lines)] // figures to read, from beginning to end

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::models::{Fake, from};
use common::{harness_with, make_folder, pump, wait_ready};
use egui_kittest::Harness;
use imai_app::ImaiApp;
use imai_app::app::finish::Step;
use imai_app::session::Decision;

/// Memory in use, in MB (Linux; 0 elsewhere).
fn memory() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}

fn files(at: &Path) -> usize {
    std::fs::read_dir(at).map_or(0, |d| {
        d.flatten()
            .map(|e| match e.path() {
                p if p.is_dir() => files(&p),
                _ => 1,
            })
            .sum()
    })
}

fn worst(h: &mut Harness<'_, ImaiApp>, n: usize, mut act: impl FnMut(&mut Harness<'_, ImaiApp>)) {
    let mut times: Vec<Duration> = (0..n)
        .map(|_| {
            let t = Instant::now();
            act(h);
            h.step();
            t.elapsed()
        })
        .collect();
    times.sort();
    println!(
        "   a frame: usual {:?}, 1 in 100 {:?}, worst {:?}",
        times[n / 2],
        times[n * 99 / 100],
        times[n - 1]
    );
}

#[test]
#[ignore = "takes minutes: run by hand, with --release"]
fn a_very_large_shoot() {
    let n: usize = std::env::var("IMAI_PHOTOS").map_or(10_000, |s| s.parse().unwrap());
    let f = make_folder(n);
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let models = from(&Arc::new(Fake::default()));
    let t = Instant::now();
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&f.root),
        Some(&tmp.path().join("settings")),
        models,
    );
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    h.state_mut().settings.notes_when_done = false;
    pump(&mut h, |h| {
        let v = h.state_mut().viewer.as_mut();
        v.is_some_and(imai_app::viewer::Viewer::current_screen_ready)
    });
    println!("{n} photos: the first one is seen after {:?}", t.elapsed());
    wait_ready(&mut h);
    println!("all read after {:?}, {} MB", t.elapsed(), memory());
    if std::env::var("IMAI_BROWSE").is_ok() {
        h.state_mut().viewer.as_mut().unwrap().keep_everything();
        println!("only going through them:");
        worst(&mut h, 3000, |h| h.key_press(egui::Key::ArrowRight));
        return;
    }
    println!("deciding:");
    let mut i = 0;
    worst(&mut h, n, |h| {
        i += 1;
        // One in five is kept.
        h.key_press(if i % 5 == 0 {
            egui::Key::P
        } else {
            egui::Key::X
        });
    });
    let v = h.state().viewer.as_ref().unwrap();
    println!("   {:?} kept and decided, {} MB", v.decided(), memory());
    h.key_press(egui::Key::Escape);
    let t = Instant::now();
    let ctx = h.ctx.clone();
    h.state_mut().sort_keepers(&ctx);
    pump(&mut h, |h| h.state().finish_step() == Some(Step::Ask));
    h.key_press(egui::Key::Enter);
    pump(&mut h, |h| {
        h.state().finish_step() == Some(Step::Sorted) && !h.state().is_saving()
    });
    h.state_mut().wait_writes(Duration::from_mins(2));
    println!(
        "saved, named and sorted after {:?}, {} MB",
        t.elapsed(),
        memory()
    );
    println!("the last page:");
    worst(&mut h, 60, |_| {});
    let kept = h.state().viewer.as_ref().unwrap().decided().0;
    println!("going through the photos after it:");
    h.key_press(egui::Key::Escape);
    worst(&mut h, 200, |h| h.key_press(egui::Key::ArrowRight));
    let t = Instant::now();
    h.state_mut().finish();
    println!("closed after {:?}, {} MB", t.elapsed(), memory());
    drop(h);
    assert!(files(&home) >= kept, "{} files for {kept}", files(&home));
}

/// Needs a small disk: `mount -t tmpfs -o size=20m none /small`, then `IMAI_SMALL_DISK=/small`.
#[test]
#[ignore = "needs a small disk: see above"]
fn a_full_disk_is_told_and_goes_on_when_there_is_room() {
    let disk = std::path::PathBuf::from(std::env::var("IMAI_SMALL_DISK").unwrap());
    let f = make_folder(30);
    for e in std::fs::read_dir(&f.root).unwrap().flatten() {
        let mut b = std::fs::read(e.path()).unwrap();
        b.extend(vec![b.len().to_le_bytes()[0]; 1_000_000]);
        std::fs::write(e.path(), b).unwrap();
    }
    let ballast = disk.join("ballast");
    std::fs::write(&ballast, vec![1u8; 12_000_000]).unwrap();
    let out = disk.join("out");
    std::fs::create_dir(&out).unwrap();
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&f.root),
        None,
        from(&Arc::new(Fake::default())),
    );
    wait_ready(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    for i in 0..15 {
        v.go(i);
        v.decide(Some(Decision::Pick), false);
    }
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out);
    let quiet = |h: &mut Harness<'_, ImaiApp>| {
        let c = &h.state().viewer.as_ref().unwrap().cull;
        !c.is_attaching() && c.pending() == 0 && !h.state().is_saving()
    };
    pump(&mut h, quiet);
    let told = h.state().viewer.as_ref().unwrap().cull.failures.clone();
    println!("told: {} failures, first: {:?}", told.len(), told.first());
    assert!(told.iter().any(|t| t.contains("the drive is full")));
    // No file that looks whole and is not.
    let picks = out.join("Picks");
    for e in std::fs::read_dir(&picks).unwrap().flatten() {
        let there = std::fs::read(e.path()).unwrap();
        let card = std::fs::read(f.root.join(e.file_name())).unwrap();
        assert!(there == card, "{} is not whole", e.path().display());
    }
    println!("{} of 15 were copied", files(&picks));
    // Room is made; saved again.
    std::fs::remove_file(&ballast).unwrap();
    h.key_press(egui::Key::Escape);
    h.step();
    h.state_mut().start_save(&ctx, &out);
    pump(&mut h, quiet);
    println!("then {} of 15", files(&picks));
    assert_eq!(files(&picks), 15);
    // The drive is pulled out, and decisions go on.
    std::fs::rename(&out, disk.join("away")).unwrap();
    let v = h.state_mut().viewer.as_mut().unwrap();
    for i in 15..18 {
        v.go(i);
        v.decide(Some(Decision::Pick), false);
    }
    h.step();
    h.state_mut().wait_writes(Duration::from_secs(20));
    h.step();
    println!(
        "pulled out: {:?}",
        h.state().viewer.as_ref().unwrap().cull.failures
    );
    assert!(
        !out.join("Picks").exists(),
        "made up for a drive that is gone"
    );
    std::fs::rename(disk.join("away"), &out).unwrap();
    h.state_mut().start_save(&ctx, &out);
    pump(&mut h, quiet);
    assert_eq!(files(&picks), 18, "back again");
    h.state_mut().finish();
}
