// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! `imai-cli search`: how well photos fit the user's words, as the app's search sees them.
//! Photos are only read.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use imai_id::image::Rgb;
use imai_id::search::{Doing, SearchModel, likeness, packed};

#[cfg(feature = "onnx")]
fn load(models: &Path) -> anyhow::Result<SearchModel> {
    let loader = imai_id::onnx::OnnxLoader {
        device: imai_id::onnx::Device::Cpu,
        threads: 0,
    };
    Ok(SearchModel::load(models, &loader, true)?)
}

#[cfg(not(feature = "onnx"))]
fn load(_: &Path) -> anyhow::Result<SearchModel> {
    bail!("this build cannot run models (feature onnx)")
}

fn models_dir(given: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    given
        .into_iter()
        .chain(imai_id::pack::installed_models_dir())
        .chain(imai_id::pack::bundled_models_dir())
        .find(|d| SearchModel::is_installed(d))
        .context("the search model is not installed: it comes with the complete Imai package")
}

pub(crate) fn search(args: &[String], out: &mut impl Write) -> anyhow::Result<bool> {
    let (models, args) = match args {
        [flag, dir, rest @ ..] if flag == "--models" => (Some(PathBuf::from(dir)), rest),
        _ => (None, args),
    };
    let [words, photos @ ..] = args else {
        bail!("search needs words and photos");
    };
    if words.starts_with("--") || photos.is_empty() {
        bail!("search needs words and at least one photo");
    }
    let mut model = load(&models_dir(models)?)?;
    let said = model.sentence(words)?.context("no words to search for")?;
    let mut found = Vec::new();
    let mut all_ok = true;
    for file in photos {
        let img =
            imai_raw::RawFile::open(Path::new(file)).and_then(|f| f.decode_thumbnail((448, 448)));
        let img = match img {
            Ok(i) => Rgb {
                width: i.width as usize,
                height: i.height as usize,
                pixels: i.pixels,
            },
            Err(e) => {
                eprintln!("{file}: {e}");
                all_ok = false;
                continue;
            }
        };
        let numbers = model.photo(&img)?;
        let bits = model.doing(&numbers);
        let doing: Vec<&str> = Doing::ALL
            .into_iter()
            .filter(|d| bits & d.bit() != 0)
            .map(Doing::name)
            .collect();
        found.push((likeness(&packed(&numbers), &said), file, doing.join(", ")));
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (score, file, doing) in found {
        writeln!(out, "{score:.3}  {file}  {doing}")?;
    }
    Ok(all_ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_needs_words_and_photos() {
        for args in [&[][..], &["bird"][..], &["--bogus", "x.jpg"][..]] {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            assert!(search(&args, &mut Vec::new()).is_err(), "{args:?}");
        }
    }
}
