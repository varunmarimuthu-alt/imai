// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Searching photos by what they show, in the user's own words.
//!
//! A second, general model (CLIP) turns a photo and a sentence into lists of numbers that are
//! alike when the sentence fits the photo. The species model cannot do this: it knows animals,
//! not "in flight" or "two of them". The same numbers tell what an animal does, with one set of
//! weights for each [`Doing`]. Everything runs on this computer.
//!
//! The words are cut up as the model learned them (byte pairs, `clip_merges.txt`, from `OpenAI`'s
//! CLIP under the MIT licence).

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use serde_json::Value;

use crate::IdError;
use crate::engine::ModelLoader;
use crate::image::{Filter, Rgb, resize};
use crate::model::{Model, Tensor};
use crate::npy::normalise;

/// Numbers that stand for a photo or a sentence.
pub const DIMS: usize = 512;
/// Pieces of a sentence the model reads, with its beginning and end.
const PIECES: usize = 77;
const BEGIN: u32 = 49_406;
const END: u32 = 49_407;

/// Cuts sentences into the model's pieces.
struct Words {
    /// Each byte as the character that stands for it.
    bytes: [char; 256],
    /// Which piece each text is.
    ids: HashMap<String, u32>,
    /// Which pairs are joined first.
    ranks: HashMap<(String, String), usize>,
}

fn words() -> &'static Words {
    static W: OnceLock<Words> = OnceLock::new();
    W.get_or_init(|| {
        // Printable bytes stand for themselves, the rest for characters from 256 on.
        let plain = |b: u32| {
            (0x21..=0x7E).contains(&b) || (0xA1..=0xAC).contains(&b) || (0xAE..=0xFF).contains(&b)
        };
        let mut bytes = ['\0'; 256];
        let mut order = Vec::with_capacity(256);
        for b in (0..256u32).filter(|b| plain(*b)) {
            let c = char::from_u32(b).unwrap_or('\0');
            bytes[b as usize] = c;
            order.push(c);
        }
        for (n, b) in (0..256u32).filter(|b| !plain(*b)).enumerate() {
            let c = u32::try_from(n)
                .ok()
                .and_then(|n| char::from_u32(256 + n))
                .unwrap_or('\0');
            bytes[b as usize] = c;
            order.push(c);
        }
        let merges: Vec<(String, String)> = include_str!("clip_merges.txt")
            .lines()
            .filter_map(|l| {
                let (a, b) = l.split_once(' ')?;
                Some((a.to_owned(), b.to_owned()))
            })
            .collect();
        let mut names: Vec<String> = order.iter().map(char::to_string).collect();
        names.extend(order.iter().map(|c| format!("{c}</w>")));
        names.extend(merges.iter().map(|(a, b)| format!("{a}{b}")));
        Words {
            bytes,
            ids: names.into_iter().zip(0..).collect(),
            ranks: merges.into_iter().zip(0..).collect(),
        }
    })
}

/// Words, single digits, endings such as "'s", and runs of other signs.
fn split(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let c: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let rest: String = c[i..c.len().min(i + 3)].iter().collect();
        let ending = ["'re", "'ve", "'ll", "'s", "'t", "'m", "'d"]
            .iter()
            .find(|e| rest.starts_with(**e));
        let run = |of: &dyn Fn(char) -> bool| c[i..].iter().take_while(|v| of(**v)).count();
        let n = if c[i].is_whitespace() {
            i += 1;
            continue;
        } else if let Some(e) = ending {
            e.chars().count()
        } else if c[i].is_alphabetic() {
            run(&char::is_alphabetic)
        } else if c[i].is_numeric() {
            1
        } else {
            run(&|v: char| !v.is_whitespace() && !v.is_alphabetic() && !v.is_numeric())
        };
        out.push(c[i..i + n].iter().collect());
        i += n;
    }
    out
}

/// The model's pieces of a sentence, without its beginning and end.
fn pieces(text: &str) -> Vec<u32> {
    let w = words();
    let mut out = Vec::new();
    for word in split(text) {
        let mut parts: Vec<String> = word
            .bytes()
            .map(|b| w.bytes[usize::from(b)].to_string())
            .collect();
        if let Some(last) = parts.last_mut() {
            last.push_str("</w>");
        }
        loop {
            let next = parts
                .windows(2)
                .filter_map(|p| {
                    let pair = (p[0].clone(), p[1].clone());
                    Some((*w.ranks.get(&pair)?, pair))
                })
                .min();
            let Some((_, (a, b))) = next else { break };
            let mut joined = Vec::with_capacity(parts.len());
            let mut i = 0;
            while i < parts.len() {
                if i + 1 < parts.len() && parts[i] == a && parts[i + 1] == b {
                    joined.push(format!("{a}{b}"));
                    i += 2;
                } else {
                    joined.push(parts[i].clone());
                    i += 1;
                }
            }
            parts = joined;
        }
        out.extend(parts.iter().filter_map(|p| w.ids.get(p)));
    }
    out
}

/// What an animal does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Doing {
    /// In flight.
    Flight,
    /// Eating, or with prey.
    Feeding,
    /// With its young.
    Young,
    /// Fighting or threatening.
    Fighting,
}

impl Doing {
    /// All of them, in the order shown.
    pub const ALL: [Self; 4] = [Self::Flight, Self::Feeding, Self::Young, Self::Fighting];

    /// Its name in the model's file.
    fn key(self) -> &'static str {
        match self {
            Self::Flight => "flight",
            Self::Feeding => "feeding",
            Self::Young => "young",
            Self::Fighting => "fighting",
        }
    }

    /// For the user.
    pub fn name(self) -> &'static str {
        match self {
            Self::Flight => "In flight",
            Self::Feeding => "Feeding",
            Self::Young => "With young",
            Self::Fighting => "Fighting",
        }
    }

    /// Its place among [`Doing::ALL`], as a bit.
    pub fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// One set of weights for a [`Doing`].
struct Tag {
    doing: Doing,
    bias: f32,
    weights: Vec<f32>,
}

/// The search model.
pub struct SearchModel {
    image: Box<dyn Model>,
    text: Option<Box<dyn Model>>,
    size: usize,
    mean: [f32; 3],
    std: [f32; 3],
    tags: Vec<Tag>,
    /// Which model this is: numbers of another cannot be compared with its own.
    pub id: String,
}

/// The folder of the search model inside the models folder.
pub const FOLDER: &str = "search";
const DESCRIPTION: &str = "search.json";

fn bad(what: &str) -> IdError {
    IdError::Pack(format!("search model: {what}"))
}

impl SearchModel {
    /// Whether it is installed beside the pack in `models`.
    pub fn is_installed(models: &Path) -> bool {
        models.join(FOLDER).join(DESCRIPTION).is_file()
    }

    /// Loads it from beside the pack in `models`; the part that reads sentences only `with_text`.
    ///
    /// # Errors
    /// If it is missing, damaged or cannot be loaded.
    pub fn load(models: &Path, loader: &dyn ModelLoader, with_text: bool) -> Result<Self, IdError> {
        let dir = models.join(FOLDER);
        let text = std::fs::read_to_string(dir.join(DESCRIPTION))?;
        let v: Value = serde_json::from_str(&text).map_err(|_| bad("its description"))?;
        let three = |key: &str| -> Result<[f32; 3], IdError> {
            let list = v.get(key).and_then(Value::as_array);
            let list: Vec<f32> = list.into_iter().flatten().filter_map(number).collect();
            list.try_into().map_err(|_| bad(key))
        };
        let mut tags = Vec::new();
        for doing in Doing::ALL {
            let Some(t) = v.get("doing").and_then(|d| d.get(doing.key())) else {
                continue;
            };
            let list = t.get("weights").and_then(Value::as_array);
            let weights: Vec<f32> = list.into_iter().flatten().filter_map(number).collect();
            let bias = t.get("bias").and_then(number);
            if weights.len() != DIMS {
                return Err(bad(doing.key()));
            }
            tags.push(Tag {
                doing,
                bias: bias.ok_or_else(|| bad(doing.key()))?,
                weights,
            });
        }
        let size = v.get("size").and_then(Value::as_u64);
        Ok(Self {
            image: loader.load(&dir.join("image.onnx"), "image", true)?,
            text: if with_text {
                Some(loader.load(&dir.join("text.onnx"), "text", true)?)
            } else {
                None
            },
            size: usize::try_from(size.unwrap_or(0))
                .ok()
                .filter(|s| (32..2048).contains(s))
                .ok_or_else(|| bad("size"))?,
            mean: three("mean")?,
            std: three("std")?,
            tags,
            id: v
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("id"))?
                .to_owned(),
        })
    }

    /// The numbers for a photo, of length one.
    ///
    /// # Errors
    /// If the model fails.
    pub fn photo(&mut self, img: &Rgb) -> Result<Vec<f32>, IdError> {
        let n = self.size;
        let input = Tensor::new(vec![1, 3, n, n], squeezed(img, n, self.mean, self.std))
            .ok_or_else(|| bad("input"))?;
        numbers(self.image.as_mut(), &input)
    }

    /// The numbers for what the user typed, of length one. `None` if it holds no words.
    ///
    /// # Errors
    /// If the model fails or was loaded without its text part.
    pub fn sentence(&mut self, typed: &str) -> Result<Option<Vec<f32>>, IdError> {
        let own = pieces(typed);
        if own.is_empty() {
            return Ok(None);
        }
        // As the model saw most of its captions.
        let mut ids = pieces("a photo of");
        ids.extend(own);
        ids.truncate(PIECES - 2);
        let mut data = vec![0.0f32; PIECES];
        let all = std::iter::once(BEGIN)
            .chain(ids)
            .chain(std::iter::once(END));
        for (d, id) in data.iter_mut().zip(all) {
            #[allow(clippy::cast_precision_loss)] // below 50,000
            {
                *d = id as f32;
            }
        }
        let input = Tensor::new(vec![1, PIECES], data).ok_or_else(|| bad("input"))?;
        let text = self.text.as_mut().ok_or_else(|| bad("no text part"))?;
        numbers(text.as_mut(), &input).map(Some)
    }

    /// Which of [`Doing`] it can tell, as [`Doing::bit`]s.
    pub fn tells(&self) -> u8 {
        self.tags.iter().fold(0, |bits, t| bits | t.doing.bit())
    }

    /// What the animal in a photo does, from the photo's numbers, as [`Doing::bit`]s.
    pub fn doing(&self, photo: &[f32]) -> u8 {
        self.tags
            .iter()
            .filter(|t| t.bias + dot(&t.weights, photo) > 0.0)
            .fold(0, |bits, t| bits | t.doing.bit())
    }
}

fn number(v: &Value) -> Option<f32> {
    #[allow(clippy::cast_possible_truncation)] // small numbers
    v.as_f64().map(|v| v as f32).filter(|v| v.is_finite())
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn numbers(model: &mut dyn Model, input: &Tensor) -> Result<Vec<f32>, IdError> {
    let out = model.run(input)?;
    let mut v = out.into_iter().next().map(|o| o.1.data).unwrap_or_default();
    if v.len() != DIMS || v.iter().any(|x| !x.is_finite()) {
        return Err(bad("its answer"));
    }
    normalise(&mut v);
    Ok(v)
}

/// The whole photo squeezed into a square: nothing is cut off, and the animal stays larger than
/// with bars above and below. On test photos this told behaviour a little better than either.
fn squeezed(img: &Rgb, n: usize, mean: [f32; 3], std: [f32; 3]) -> Vec<f32> {
    let small = resize(img, n, n, Filter::Bicubic);
    (0..3)
        .flat_map(|c| {
            small
                .pixels
                .iter()
                .skip(c)
                .step_by(3)
                .map(move |v| (f32::from(*v) / 255.0 - mean[c]) / std[c])
        })
        .collect()
}

/// Numbers in a byte each, for keeping: likeness changes by less than a hundredth.
pub fn packed(v: &[f32]) -> Vec<i8> {
    #[allow(clippy::cast_possible_truncation)] // clamped
    v.iter()
        .map(|x| (x * SCALE).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

/// Numbers of length one are seldom beyond a third.
const SCALE: f32 = 380.0;

/// How alike a kept photo and a sentence are, -1 to 1.
pub fn likeness(photo: &[i8], sentence: &[f32]) -> f32 {
    photo
        .iter()
        .zip(sentence)
        .map(|(a, b)| f32::from(*a) * b)
        .sum::<f32>()
        / SCALE
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;
    use crate::model::FnModel;

    const GOLDEN: &[(&str, &[u32])] = &[
        ("a bird in flight", &[320, 3329, 530, 3795]),
        (
            "Two kingfishers, fighting!",
            &[1237, 2365, 42065, 267, 4652, 256],
        ),
        (
            "mother's calf  at 10:30",
            &[3050, 568, 17508, 536, 272, 271, 281, 274, 271],
        ),
        ("Ünal's öland", &[6522, 3119, 568, 7255, 973]),
    ];

    #[test]
    fn sentences_are_cut_up_as_the_model_learned_them() {
        // From open_clip's own tokenizer.
        for (text, want) in GOLDEN {
            assert_eq!(pieces(text), *want, "{text}");
        }
        assert_eq!(pieces("  "), Vec::<u32>::new());
    }

    struct Fake;

    impl ModelLoader for Fake {
        fn load(&self, path: &Path, _: &str, _: bool) -> Result<Box<dyn Model>, IdError> {
            let is_text = path.ends_with("text.onnx");
            Ok(Box::new(FnModel(move |t: &Tensor| {
                let mut v = vec![0.0; DIMS];
                if is_text {
                    assert_eq!(t.shape, [1, PIECES]);
                    v[0] = 1.0;
                } else {
                    v[0] = t.data.iter().sum::<f32>();
                    v[1] = 1.0;
                }
                vec![("out".into(), Tensor::new(vec![1, DIMS], v).unwrap())]
            })))
        }
    }

    fn installed(tag: f64) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join(FOLDER)).unwrap();
        let mut w = vec![0.0; DIMS];
        w[1] = tag;
        let v = serde_json::json!({"id": "x", "size": 32, "mean": [0.5, 0.5, 0.5],
            "std": [0.5, 0.5, 0.5], "doing": {"flight": {"bias": -0.5, "weights": w}}});
        std::fs::write(d.path().join(FOLDER).join(DESCRIPTION), v.to_string()).unwrap();
        d
    }

    #[test]
    fn a_photo_and_a_sentence_are_compared_and_what_it_does_is_told() {
        let d = installed(1.0);
        assert!(SearchModel::is_installed(d.path()));
        let mut m = SearchModel::load(d.path(), &Fake, true).unwrap();
        let bright = m.photo(&Rgb::filled(60, 40, [255; 3])).unwrap();
        let dark = m.photo(&Rgb::filled(60, 40, [0; 3])).unwrap();
        let said = m.sentence("something bright").unwrap().unwrap();
        let of = |v: &[f32]| likeness(&packed(v), &said);
        assert!(
            of(&bright) > 0.3 && of(&dark) < -0.3,
            "{} {}",
            of(&bright),
            of(&dark)
        );
        assert_eq!(m.sentence(" \n").unwrap(), None);
        // Grey: nothing but the second number is left.
        let grey = m.photo(&Rgb::filled(8, 8, [128; 3])).unwrap();
        assert!(m.doing(&grey) == Doing::Flight.bit() || grey[1] < 0.5);
        assert_eq!(m.doing(&[0.0; DIMS]), 0);
    }

    #[test]
    fn a_damaged_description_is_refused() {
        let d = installed(1.0);
        let file = d.path().join(FOLDER).join(DESCRIPTION);
        for text in [
            "",
            "{}",
            r#"{"id": "x", "size": 32, "mean": [1], "std": [1,1,1]}"#,
        ] {
            std::fs::write(&file, text).unwrap();
            assert!(SearchModel::load(d.path(), &Fake, false).is_err(), "{text}");
        }
    }

    #[test]
    fn a_wide_photo_is_seen_whole() {
        let mut img = Rgb::filled(100, 50, [0, 0, 255]);
        for y in 0..50 {
            // Red at the right edge.
            img.pixels[(y * 100 + 99) * 3] = 255;
            img.pixels[(y * 100 + 98) * 3] = 255;
        }
        let v = squeezed(&img, 32, [0.5; 3], [0.5; 3]);
        assert_eq!(v.len(), 3 * 32 * 32);
        assert!(v[..32 * 32].chunks(32).all(|r| r[0] < -0.9 && r[31] > 0.0));
        assert!(v[2 * 32 * 32..].iter().all(|b| *b > 0.9));
    }
}
