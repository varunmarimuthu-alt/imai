// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Imai is killed at any moment, again and again, while it culls, copies, names and sorts. No
//! decision made a while ago is lost, the card stays as it was, no file under its own name is
//! ever half written, and the next time everything ends up where it belongs, once.
//! `IMAI_KILLS` and `IMAI_SEED` ask for more.

#![allow(
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::many_single_char_names
)]

mod common;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use common::models::{Fake, from};
use common::{harness_with, make_folder, pump, wait_ready};
use egui_kittest::Harness;
use imai_app::ImaiApp;
use imai_app::naming::Name;
use imai_app::session::Decision;

/// A decision older than this when Imai is killed must be there again, in milliseconds.
const LATE: u128 = 2000;

type Files = BTreeMap<PathBuf, (Vec<u8>, SystemTime)>;

fn snapshot(root: &Path) -> Files {
    let (mut out, mut stack) = (BTreeMap::new(), vec![root.to_path_buf()]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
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

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 16) % n as u64).unwrap()
    }
}

/// Milliseconds since 1970.
fn now() -> u128 {
    let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    t.unwrap().as_millis()
}

fn name(i: usize) -> Name {
    let (group, common) = [
        ("birds", "Indian Pitta"),
        ("birds", "House Crow"),
        ("mammals", "Lion"),
        ("", "Tree frog"),
    ][i];
    Name {
        group: group.into(),
        common: common.into(),
        ..Name::default()
    }
}

fn open(at: &Path) -> Harness<'static, ImaiApp> {
    let models = from(&std::sync::Arc::new(Fake::default()));
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&at.join("card")),
        Some(&at.join("settings")),
        models,
    );
    h.state_mut().settings.notes_when_done = false;
    wait_ready(&mut h);
    pump(&mut h, |h| {
        !h.state().viewer.as_ref().unwrap().cull.is_attaching()
    });
    if h.state().viewer.as_ref().unwrap().cull.output().is_none() {
        let ctx = h.ctx.clone();
        h.state_mut().start_save(&ctx, &at.join("out"));
        pump(&mut h, |h| {
            h.state().viewer.as_ref().unwrap().cull.output().is_some()
        });
    }
    h
}

fn decisions(h: &Harness<'_, ImaiApp>) -> BTreeMap<String, String> {
    let v = h.state().viewer.as_ref().unwrap();
    let all = v.lib.photos.iter();
    all.map(|p| (p.name.clone(), format!("{:?}", v.cull.decision(p))))
        .collect()
}

/// What runs until it is killed; or, asked to end, puts everything in its place.
#[test]
#[ignore = "started by the test below"]
fn child() {
    let at = PathBuf::from(std::env::var("IMAI_CHILD").unwrap());
    let mut dice = Dice(std::env::var("IMAI_DICE").unwrap().parse().unwrap());
    let mut h = open(&at);
    let mut log = std::fs::File::create(at.join("log")).unwrap();
    for (n, d) in decisions(&h) {
        writeln!(log, "found {n} {d}").unwrap();
    }
    writeln!(log, "ready").unwrap();
    if std::env::var("IMAI_END").is_ok() {
        h.state_mut().viewer.as_mut().unwrap().sort_named();
        h.step();
        h.state_mut().wait_writes(Duration::from_mins(1));
        let v = h.state().viewer.as_ref().unwrap();
        eprintln!(
            "saves as it goes: {:?}, failures: {:?}, status: {:?}",
            v.cull.mode, v.cull.failures, v.cull.status
        );
        h.state_mut().finish();
        return;
    }
    loop {
        let v = h.state_mut().viewer.as_mut().unwrap();
        match dice.roll(12) {
            0 => {
                v.sort_named();
            }
            1 | 2 => {
                let rows = v.name_rows();
                if !rows.is_empty() {
                    let ids = rows[dice.roll(rows.len())].ids.clone();
                    v.names.confirm(&ids, Some(name(dice.roll(4))));
                }
            }
            r => {
                let i = dice.roll(v.len());
                let d = [
                    Some(Decision::Pick),
                    Some(Decision::Pick),
                    Some(Decision::Reject),
                    None,
                ][r % 4];
                v.go(i);
                v.decide(d, false);
                let n = v.lib.photos[i].name.clone();
                writeln!(log, "did {n} {d:?}").unwrap();
                writeln!(log, "at {n} {}", now()).unwrap();
            }
        }
        h.step();
        std::thread::sleep(Duration::from_millis(dice.roll(4) as u64));
    }
}

fn start(at: &Path, dice: u64, end: bool) -> std::process::Child {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "child", "--ignored", "--nocapture"])
        .env("IMAI_CHILD", at)
        .env("IMAI_DICE", dice.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(at.join("stderr")).unwrap());
    if end {
        c.env("IMAI_END", "1");
    }
    let _ = std::fs::remove_file(at.join("log"));
    c.spawn().unwrap()
}

/// The copies in the output that carry their own name, each compared with the card.
fn copies(at: &Path, card: &Files) -> BTreeMap<String, Vec<PathBuf>> {
    let mut all: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for (p, (bytes, _)) in snapshot(&at.join("out")) {
        let n = p.file_name().unwrap().to_string_lossy().into_owned();
        if n.starts_with(".imai-tmp-") || n.starts_with("imai-") {
            continue;
        }
        // A second copy has a number.
        let n = match n.split_once("-2.") {
            Some((a, b)) => format!("{a}.{b}"),
            None => n,
        };
        let original = card.get(&at.join("card").join(&n));
        assert!(
            original.is_some_and(|o| o.0 == bytes),
            "{} is not what is on the card",
            p.display()
        );
        all.entry(n).or_default().push(p);
    }
    all
}

#[test]
fn killed_at_any_moment_nothing_is_lost() {
    let number = |name: &str, usual: u64| std::env::var(name).map_or(usual, |s| s.parse().unwrap());
    let (kills, seed) = (number("IMAI_KILLS", 6), number("IMAI_SEED", 1));
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let f = make_folder(40);
    let at = f.root.parent().unwrap().to_path_buf();
    std::fs::rename(&f.root, at.join("card")).unwrap();
    // Every photo is another one, and long enough to be caught half copied.
    for (i, e) in std::fs::read_dir(at.join("card")).unwrap().enumerate() {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(e.unwrap().path())
            .unwrap();
        file.write_all(&vec![u8::try_from(i).unwrap(); 700_000])
            .unwrap();
    }
    std::fs::create_dir(at.join("out")).unwrap();
    let card = snapshot(&at.join("card"));
    let mut known: BTreeMap<String, String> = BTreeMap::new();
    let (mut worst, mut lost) = (0, 0);
    let mut times: BTreeMap<String, u128> = BTreeMap::new();
    let mut check_log = |known: &mut BTreeMap<String, String>, round: u64, killed: u128| {
        let log = std::fs::read_to_string(at.join("log")).unwrap_or_default();
        let read = |kind: &str| -> Vec<(String, String)> {
            log.lines()
                .filter_map(|l| l.strip_prefix(kind)?.trim().split_once(' '))
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .collect()
        };
        let found: BTreeMap<_, _> = read("found").into_iter().collect();
        for (n, d) in known.iter() {
            if found.get(n).is_none_or(|f| f == d) {
                continue;
            }
            // How long before the kill it was made.
            let age = killed.saturating_sub(times.get(n).copied().unwrap_or(0));
            worst = worst.max(age);
            lost += 1;
            assert!(
                age < LATE,
                "round {round}: {n} is {:?}, not {d}, decided {age} ms before",
                found.get(n)
            );
        }
        for (n, t) in read("at") {
            times.insert(n, t.parse::<u128>().unwrap());
        }
        known.extend(found);
        known.extend(read("did"));
    };
    let mut killed = 0;
    for round in 0..kills {
        let mut c = start(&at, dice.0, false);
        let t = std::time::Instant::now();
        while !std::fs::read_to_string(at.join("log")).is_ok_and(|l| l.contains("ready")) {
            assert!(
                c.try_wait().unwrap().is_none() && t.elapsed() < Duration::from_mins(2),
                "round {round}: {}",
                std::fs::read_to_string(at.join("stderr")).unwrap()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(dice.roll(1500) as u64));
        assert!(
            c.try_wait().unwrap().is_none(),
            "round {round}: it ended by itself: {}",
            std::fs::read_to_string(at.join("stderr")).unwrap()
        );
        let before = std::mem::replace(&mut killed, now());
        c.kill().unwrap();
        c.wait().unwrap();
        assert!(
            snapshot(&at.join("card")) == card,
            "round {round}: the card"
        );
        copies(&at, &card);
        check_log(&mut known, round, before);
    }
    // Once more, to the end.
    let status = start(&at, 1, true).wait().unwrap();
    let why = std::fs::read_to_string(at.join("stderr")).unwrap();
    assert!(status.success(), "{why}");
    check_log(&mut known, kills, killed);
    assert!(snapshot(&at.join("card")) == card, "the card");
    let there = copies(&at, &card);
    if std::env::var("IMAI_KEEP").is_ok() {
        println!("{why}\n{}", at.display());
        std::mem::forget(f);
    }
    // Killed after a copy got its name and before it was written down, Imai cannot tell it from
    // one the user put there, so it stays: at most one a time.
    let mut extra = 0;
    for (n, d) in &known {
        let is = there.get(n).map_or(0, Vec::len);
        if d.contains("Pick") {
            assert!(is > 0, "{n} was picked and is not there");
            extra += is - 1;
        } else {
            extra += is;
        }
    }
    assert!(extra as u64 <= kills, "{extra} copies too many: {there:?}");
    println!(
        "killed {kills} times, seed {seed}: {} picks in place, {extra} copies too many, {lost} decisions lost, the oldest {worst} ms old",
        there.len()
    );
}
