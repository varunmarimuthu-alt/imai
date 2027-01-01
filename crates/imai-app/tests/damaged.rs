// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Imai's own files damaged in every way a disk or a power cut can think of: cut short, full of
//! zeros, a byte turned, a value of the wrong kind. Imai opens all the same, every page draws,
//! the card is untouched, and nothing lands outside the output folder or over what is in it.
//! `IMAI_SEED` tries other damage; `IMAI_ROUNDS` more of it.

#![allow(
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::unnecessary_debug_formatting,
    missing_docs
)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::models::{Fake, from};
use common::{harness_with, make_folder, pump, wait_ready};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use imai_app::ImaiApp;
use serde_json::{Value, json};

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let (mut out, mut stack) = (BTreeMap::new(), vec![root.to_path_buf()]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(b) = std::fs::read(&p) {
                out.insert(p.strip_prefix(root).unwrap().to_path_buf(), b);
            }
        }
    }
    out
}

fn put(root: &Path, all: &BTreeMap<PathBuf, Vec<u8>>) {
    for (p, b) in all {
        let to = root.join(p);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, b).unwrap();
    }
}

/// How many values are in `v`, itself included.
fn count(v: &Value) -> usize {
    1 + match v {
        Value::Array(a) => a.iter().map(count).sum(),
        Value::Object(o) => o.values().map(count).sum(),
        _ => 0,
    }
}

/// The `n`-th value in `v`.
fn nth<'a>(v: &'a mut Value, n: &mut usize) -> Option<&'a mut Value> {
    if *n == 0 {
        return Some(v);
    }
    *n -= 1;
    match v {
        Value::Array(a) => a.iter_mut().find_map(|v| nth(v, n)),
        Value::Object(o) => o.values_mut().find_map(|v| nth(v, n)),
        _ => None,
    }
}

struct Roll(u64);

impl Roll {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 16) % n.max(1) as u64).unwrap()
    }
}

/// `bytes` damaged, and how.
fn damage(bytes: &[u8], roll: &mut Roll) -> (Vec<u8>, String) {
    let mut b = bytes.to_vec();
    match roll.below(8) {
        0 => {
            let n = roll.below(b.len());
            b.truncate(n);
            (b, format!("cut at {n}"))
        }
        1 => (vec![0; b.len()], "zeros".into()),
        2 if !b.is_empty() => {
            let at = roll.below(b.len());
            b[at] ^= 1 << roll.below(8);
            (b, format!("a bit at {at}"))
        }
        _ => {
            let Ok(mut v) = serde_json::from_slice::<Value>(&b) else {
                let n = roll.below(b.len());
                b.truncate(n);
                return (b, format!("cut at {n}"));
            };
            let odd = [
                json!(null),
                json!(-1),
                json!(0),
                json!(1e300),
                json!(u64::MAX),
                json!(i64::MIN),
                json!(0.5),
                json!(true),
                json!(""),
                json!("é"),
                json!("../../../outside"),
                json!("/outside"),
                json!("CON"),
                json!("\u{0}a|b|c\n".repeat(50)),
                json!([]),
                json!([[], {}, null, 7]),
                json!({}),
                json!({"a": {"b": []}}),
            ];
            let mut n = roll.below(count(&v));
            let what = format!("value {n}");
            let new = odd[roll.below(odd.len())].clone();
            let what = format!("{what} now {new:.60}");
            if let Some(at) = nth(&mut v, &mut n) {
                *at = new;
            }
            (serde_json::to_vec(&v).unwrap(), what)
        }
    }
}

/// Looks at everything that draws from the records.
fn look_around(h: &mut Harness<'_, ImaiApp>) {
    for k in [Key::G, Key::G, Key::F, Key::F, Key::ArrowRight, Key::End] {
        h.key_press(k);
        h.step();
    }
    for k in [Key::N, Key::Comma] {
        h.key_press_modifiers(Modifiers::COMMAND, k);
        h.step();
        h.step();
        h.key_press(Key::Escape);
        h.step();
    }
}

#[test]
fn damaged_records_never_stop_imai_or_touch_photos() {
    let number = |name: &str, usual: u64| std::env::var(name).map_or(usual, |s| s.parse().unwrap());
    let (seed, rounds) = (number("IMAI_SEED", 1), number("IMAI_ROUNDS", 12));
    let f = make_folder(12);
    let card = files(&f.root);
    let tmp = tempfile::tempdir().unwrap();
    let (settings, out) = (tmp.path().join("settings"), tmp.path().join("Culled"));
    let models = || from(&Arc::new(Fake::default()));
    let open = || harness_with(egui::Theme::Dark, Some(&f.root), Some(&settings), models());

    std::fs::create_dir_all(&out).unwrap();
    let mut h = open();
    h.state_mut().settings.keepers_home = Some(out.to_string_lossy().into_owned());
    wait_ready(&mut h);
    for k in [
        Key::P,
        Key::X,
        Key::P,
        Key::Num4,
        Key::P,
        Key::P,
        Key::X,
        Key::P,
    ] {
        h.key_press(k);
        h.step();
        h.step();
    }
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.decided().0 >= 3
    });
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    h.state_mut().finish();
    drop(h);
    let (good, kept) = (files(&settings), files(&out));
    println!("records: {:?}", good.keys().collect::<Vec<_>>());
    println!("output: {:?}", kept.keys().collect::<Vec<_>>());
    assert!(!kept.is_empty());

    let mut roll = Roll(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let records: Vec<(bool, PathBuf)> = good
        .keys()
        .map(|p| (true, p.clone()))
        .chain(
            kept.keys()
                .filter(|p| p.extension().is_some_and(|e| e == "json" || e == "xmp"))
                .map(|p| (false, p.clone())),
        )
        .collect();
    let is_photo = |p: &Path| p.extension().is_some_and(|e| e == "NEF" || e == "JPG");
    for round in 0..rounds {
        let _ = std::fs::remove_dir_all(&settings);
        let _ = std::fs::remove_dir_all(&out);
        put(&settings, &good);
        put(&out, &kept);
        let mut told = Vec::new();
        for _ in 0..=roll.below(3) {
            let (own, p) = &records[roll.below(records.len())];
            let at = if *own { &settings } else { &out }.join(p);
            let (b, how) = damage(&std::fs::read(&at).unwrap(), &mut roll);
            std::fs::write(&at, b).unwrap();
            told.push(format!("{}: {how}", p.display()));
        }
        println!("round {round}: {told:?}");
        let mut h = open();
        pump(&mut h, |h| {
            h.state().viewer.as_ref().is_some_and(|v| v.ready)
        });
        for _ in 0..5 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        look_around(&mut h);
        h.state_mut().finish();
        drop(h);
        assert_eq!(files(&f.root), card, "seed {seed}, {told:?}");
        // Only the two folders, and the photos in them are whole.
        let beside: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(beside.len() <= 2, "seed {seed}, {told:?}: {beside:?}");
        let now = files(&out);
        for (p, b) in now.iter().filter(|(p, _)| is_photo(p)) {
            let name = Path::new(p.file_name().unwrap());
            assert_eq!(card.get(name), Some(b), "seed {seed}, {told:?}: {p:?}");
        }
        let gone: Vec<_> = kept
            .keys()
            .filter(|p| is_photo(p) && !now.contains_key(*p))
            .collect();
        if !gone.is_empty() {
            println!("  gone from the output: {gone:?}");
        }
    }
}
