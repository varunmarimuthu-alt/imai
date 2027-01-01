// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Names real field photos, for .github/workflows/regions.yml: `IMAI_ID_PACK` is an installed
//! model pack, `IMAI_FIELD` a folder of `<group>/<species>/<photo>` whose photos know their place
//! and date (`tools/fetch_field_photos.py`). One line a photo: what it is, and the likeliest names
//! before the place counts, with what is known about each of them there. The weights of
//! `imai_id::lists` were chosen from these.

#![cfg(feature = "onnx")]
#![allow(clippy::unwrap_used, clippy::print_stdout)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use imai_id::onnx::{Device, OnnxLoader};
use imai_id::{Engine, EngineConfig, Group, Pack, locality::Locality, photo};

fn inside(p: &std::path::Path) -> BTreeSet<PathBuf> {
    let all = std::fs::read_dir(p).unwrap();
    all.map(|e| e.unwrap().path()).collect()
}

fn name(p: &std::path::Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
#[ignore = "needs an installed model pack and photos"]
fn field_photos() {
    let (Some(pack), Some(root)) = (
        std::env::var_os("IMAI_ID_PACK"),
        std::env::var_os("IMAI_FIELD"),
    ) else {
        println!("skipped");
        return;
    };
    let pack = Pack::open(&PathBuf::from(pack), false, Some(&Group::NAMED)).unwrap();
    let loader = OnnxLoader {
        threads: 4,
        device: Device::Cpu,
    };
    let mut eng = Engine::load(&pack, &loader, EngineConfig::default()).unwrap();
    let loc = Locality::load(&pack).unwrap();
    for group in inside(&PathBuf::from(root)) {
        let Some(g) = Group::from_key(&name(&group)) else {
            continue;
        };
        for species in inside(&group) {
            let truth = eng.group(g).unwrap().taxonomy.find(&name(&species));
            if truth.is_none() {
                println!("UNKNOWN {}", name(&species));
            }
            for file in inside(&species) {
                let Ok(p) = photo::load(&file) else {
                    println!("UNREADABLE {}", name(&file));
                    continue;
                };
                let id = eng.identify(&p.pixels, p.focus, &BTreeMap::new()).unwrap();
                let place = loc.place(p.gps, None);
                let known = |month| {
                    let place = place.as_ref();
                    place
                        .map(|a| loc.priors(a, month, None).priors)
                        .unwrap_or_default()
                };
                let with = eng.rescore(&id, &known(p.month));
                let m = eng.group(g).unwrap();
                let plain = m.probabilities(&id.embedding, eng.logit_scale(), None);
                let mut order: Vec<usize> = (0..plain.len()).collect();
                order.sort_by(|&a, &b| plain[b].total_cmp(&plain[a]));
                let (place_only, all) = (known(None), known(p.month));
                let of = |w: &BTreeMap<Group, Vec<f32>>, i: usize| w.get(&g).map(|w| w[i]);
                let rows: Vec<_> = order
                    .iter()
                    .take(60)
                    .copied()
                    .chain(truth)
                    .map(|i| {
                        serde_json::json!([
                            i,
                            m.taxonomy.species[i].scientific,
                            plain[i],
                            of(&place_only, i),
                            of(&all, i),
                            loc.records(g, place.as_ref(), i)
                        ])
                    })
                    .collect();
                let line = serde_json::json!({"photo": name(&file), "truth": truth,
                    "name": name(&species), "group": g.key(), "month": p.month, "gps": p.gps,
                    "route": id.route.iter().take(2).map(|(l, p)| (l, p)).collect::<Vec<_>>(),
                    "now": with.best().map(|b| (&b.species.scientific, b.probability)),
                    "status": format!("{:?}", with.status), "found": format!("{:?}", id.found_by),
                    "records": loc.records_of(g, place.as_ref()), "rows": rows});
                println!("PHOTO {line}");
            }
        }
    }
}
