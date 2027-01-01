// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Learning where faces are from the user, who says "this is the face" where the finder
//! ([`crate::head`]) pointed elsewhere.
//!
//! A lesson is what the encoder holds for the field the user showed, and for the field most like a
//! face elsewhere in the same picture. From lessons comes a small change to the finder's weights
//! ([`Lessons::learn`]). It is used only when it proves right on lessons it was not made from: it
//! has to put right clearly more than chance would, and must not spoil faces that were found well
//! before (`sound`, noted by the way while photos are measured).

use serde::{Deserialize, Serialize};

/// The most lessons kept, the oldest go first.
const MOST: usize = 200;
/// The most faces found well that are kept to compare with.
const MOST_SOUND: usize = 80;
/// Faces shown by the user before anything is learned.
pub const ENOUGH: usize = 8;
/// How clearly the right field should beat the other.
const MARGIN: f32 = 1.0;
/// Lessons are kept as whole numbers, this many to one.
const FINE: f32 = 32.0;
/// In how many parts the lessons are tried on one another.
const PARTS: usize = 5;

/// What the encoder holds for a field, evened out (mean 0, spread 1).
pub type Field = Vec<f32>;

/// The right field and its rival in one picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lesson {
    /// Which photo, as a number that does not tell its name: one shown again replaces the first.
    pub key: String,
    /// The face.
    #[serde(with = "text")]
    right: Vec<i8>,
    /// The field most like a face elsewhere.
    #[serde(with = "text")]
    rival: Vec<i8>,
}

/// Numbers as text, two letters each: a tenth of the time and half the room of a list.
mod text {
    use serde::{Deserialize as _, Deserializer, Serializer, de::Error as _};

    const LETTERS: &[u8; 16] = b"0123456789abcdef";

    pub(super) fn serialize<S: Serializer>(v: &[i8], s: S) -> Result<S::Ok, S::Error> {
        let letters = v.iter().flat_map(|v| {
            let b = usize::from(v.cast_unsigned());
            [LETTERS[b >> 4], LETTERS[b & 15]].map(char::from)
        });
        s.serialize_str(&letters.collect::<String>())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<i8>, D::Error> {
        let t = String::deserialize(d)?;
        let digit = |b: u8| {
            char::from(b)
                .to_digit(16)
                .and_then(|d| u8::try_from(d).ok())
        };
        t.as_bytes()
            .chunks(2)
            .map(|p| match p {
                [a, b] => Some((digit(*a)? << 4 | digit(*b)?).cast_signed()),
                _ => None,
            })
            .collect::<Option<Vec<i8>>>()
            .ok_or_else(|| D::Error::custom("not two hexadecimal letters each"))
    }
}

#[allow(clippy::cast_possible_truncation)] // clamped
fn coarse(v: &[f32]) -> Vec<i8> {
    v.iter()
        .map(|v| (v * FINE).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

impl Lesson {
    /// From the two fields.
    pub fn new(key: String, right: &[f32], rival: &[f32]) -> Self {
        Self {
            key,
            right: coarse(right),
            rival: coarse(rival),
        }
    }

    /// The right field less its rival.
    fn apart(&self) -> Field {
        let pairs = self.right.iter().zip(&self.rival);
        pairs
            .map(|(a, b)| (f32::from(*a) - f32::from(*b)) / FINE)
            .collect()
    }
}

/// What was learned: added to the finder's weights.
#[derive(Debug, Clone, PartialEq)]
pub struct Correction {
    /// A change for each weight.
    pub change: Vec<f32>,
    /// Faces it was learned from.
    pub from: usize,
    /// Of those, found by the finder as it came.
    pub before: usize,
    /// Of those, found by a change made without them.
    pub after: usize,
    /// Faces found well before that would be lost.
    pub spoiled: usize,
}

impl Correction {
    /// Whether it does better than the finder as it came, on faces it has not seen: beyond luck
    /// (each face it puts right against each it loses, one in twenty by chance), and spoiling next
    /// to nothing.
    pub fn is_better(&self) -> bool {
        let gained = self.after.saturating_sub(self.before);
        gained >= 5 && self.after * 10 >= self.from * 6 && self.spoiled * 40 <= self.from.max(40)
    }
}

/// All that the user has shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lessons {
    /// Shown by the user.
    pub shown: Vec<Lesson>,
    /// Found well by the finder itself.
    pub sound: Vec<Lesson>,
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// The smallest change to `weights` that puts every one of `apart` right, as far as it can without
/// growing large.
fn fit<'a>(weights: &[f32], apart: &(impl Iterator<Item = &'a Field> + Clone)) -> Field {
    let mut change = vec![0.0; weights.len()];
    let most = dot(weights, weights).sqrt();
    for _ in 0..12 {
        let mut worst = 0.0f32;
        for a in apart.clone() {
            let short = MARGIN - dot(weights, a) - dot(&change, a);
            let size = dot(a, a);
            if short <= 0.0 || size <= 0.0 {
                continue;
            }
            worst = worst.max(short);
            let step = short / size;
            for (c, a) in change.iter_mut().zip(a) {
                *c += step * a;
            }
            let long = dot(&change, &change).sqrt();
            if long > most {
                for c in &mut change {
                    *c *= most / long;
                }
            }
        }
        if worst < 0.05 {
            break;
        }
    }
    change
}

impl Lessons {
    /// Takes in a face the user showed.
    pub fn show(&mut self, lesson: Lesson) {
        self.shown.retain(|l| l.key != lesson.key);
        self.shown.push(lesson);
        let over = self.shown.len().saturating_sub(MOST);
        self.shown.drain(..over);
    }

    /// Takes in a face the finder is very sure of.
    pub fn note(&mut self, lesson: Lesson) {
        // One the user has shown is known better.
        if self.shown.iter().any(|l| l.key == lesson.key) {
            return;
        }
        self.sound.retain(|l| l.key != lesson.key);
        self.sound.push(lesson);
        let over = self.sound.len().saturating_sub(MOST_SOUND);
        self.sound.drain(..over);
    }

    /// The user takes back what they showed in a photo.
    pub fn take_back(&mut self, key: &str) -> bool {
        let n = self.shown.len();
        self.shown.retain(|l| l.key != key);
        self.shown.len() != n
    }

    /// Learns from all of it, for a finder with these weights. `None` before there is enough.
    pub fn learn(&self, weights: &[f32]) -> Option<Correction> {
        let fits = |l: &&Lesson| l.right.len() == weights.len() && l.rival.len() == weights.len();
        let shown: Vec<Field> = self.shown.iter().filter(fits).map(Lesson::apart).collect();
        let sound: Vec<Field> = self.sound.iter().filter(fits).map(Lesson::apart).collect();
        if shown.len() < ENOUGH {
            return None;
        }
        let right = |change: &[f32], a: &Field| dot(weights, a) + dot(change, a) > 0.0;
        let as_it_came = vec![0.0; weights.len()];
        let before = shown.iter().filter(|a| right(&as_it_came, a)).count();
        let (mut after, mut spoiled) = (0, 0);
        for part in 0..PARTS {
            let held = |i: usize| i % PARTS == part;
            let rest =
                |v: &'_ [Field]| -> Vec<usize> { (0..v.len()).filter(|i| !held(*i)).collect() };
            let (a, b) = (rest(&shown), rest(&sound));
            let from = a.iter().map(|&i| &shown[i]);
            let change = fit(weights, &from.chain(b.iter().map(|&i| &sound[i])));
            let of = |v: &[Field], ok: bool| {
                let v = v.iter().enumerate().filter(|(i, _)| held(*i));
                v.filter(|(_, f)| right(&change, f) == ok).count()
            };
            after += of(&shown, true);
            spoiled += of(&sound, false);
        }
        Some(Correction {
            change: fit(weights, &shown.iter().chain(&sound)),
            from: shown.len(),
            before,
            after,
            spoiled,
        })
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::many_single_char_names
)] // tests
mod tests {
    use super::*;

    const DIMS: usize = 64;

    /// Repeatable noise from -1 to 1.
    struct Dice(u32);
    impl Dice {
        fn roll(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
        }
        /// A field with much of feature `a`, and little or less of feature `b`.
        fn field(&mut self, a: usize, b: usize, with: f32) -> Field {
            let mut v: Field = (0..DIMS).map(|_| self.roll() * 0.5).collect();
            v[a] += 2.0;
            v[b] += with;
            v
        }
    }

    /// The finder as it came: a face has feature 0.
    fn came() -> Vec<f32> {
        let mut w = vec![0.0; DIMS];
        w[0] = 1.0;
        w
    }

    #[test]
    fn what_faces_have_in_common_is_learned_and_the_old_ones_stay() {
        let mut d = Dice(7);
        let mut l = Lessons::default();
        for i in 0..40 {
            // Ordinary faces: feature 0.
            let (r, w) = (d.field(0, 9, 0.0), d.field(5, 9, 0.0));
            l.note(Lesson::new(format!("s{i}"), &r, &w));
        }
        assert!(l.learn(&came()).is_none());
        for i in 0..24 {
            // An animal whose tail has feature 0 and whose face has feature 1.
            let (r, w) = (d.field(1, 9, 0.0), d.field(0, 2, 1.5));
            l.show(Lesson::new(format!("{i}"), &r, &w));
        }
        let c = l.learn(&came()).unwrap();
        assert!(c.before < 6 && c.after > 20 && c.is_better(), "{c:?}");
        assert!(c.spoiled <= 1, "{c:?}");
        // New faces of both kinds are found.
        let mut right = 0;
        for _ in 0..20 {
            for (r, w) in [
                (d.field(1, 9, 0.0), d.field(0, 2, 1.5)),
                (d.field(0, 9, 0.0), d.field(5, 9, 0.0)),
            ] {
                let like = |f: &Field| dot(&came(), f) + dot(&c.change, f);
                right += usize::from(like(&r) > like(&w));
            }
        }
        assert!(right >= 36, "{right} of 40");
    }

    #[test]
    fn what_has_nothing_in_common_is_not_used() {
        for seed in 1..6 {
            let mut d = Dice(seed);
            let mut l = Lessons::default();
            for i in 0..40 {
                // The user looked at wings, feet, the ground: anything.
                let any = |d: &mut Dice| 3 + ((d.roll() + 1.0) * 25.0) as usize;
                let (a, b) = (any(&mut d), any(&mut d));
                let (r, w) = (d.field(a, 60, 0.0), d.field(0, b, 1.0));
                l.show(Lesson::new(i.to_string(), &r, &w));
                let (r, w) = (d.field(0, 9, 0.0), d.field(5, 9, 0.0));
                l.note(Lesson::new(format!("s{i}"), &r, &w));
            }
            let c = l.learn(&came()).unwrap();
            assert!(!c.is_better(), "{seed}: {c:?}");
        }
    }

    #[test]
    fn a_photo_shown_again_counts_once_and_can_be_taken_back() {
        let mut l = Lessons::default();
        let f = |v: f32| vec![v; DIMS];
        l.note(Lesson::new("a".into(), &f(1.0), &f(0.0)));
        l.show(Lesson::new("a".into(), &f(1.0), &f(0.0)));
        l.show(Lesson::new("a".into(), &f(2.0), &f(0.0)));
        assert_eq!(l.shown.len(), 1);
        for i in 0..300 {
            l.show(Lesson::new(i.to_string(), &f(1.0), &f(0.0)));
        }
        assert_eq!(l.shown.len(), MOST);
        assert!(l.take_back("299") && !l.take_back("299"));
        // Of another encoder: left alone.
        assert!(l.learn(&[1.0; 8]).is_none());
        let kept = serde_json::to_vec(&l).unwrap();
        assert_eq!(
            serde_json::from_slice::<Lessons>(&kept).unwrap().shown,
            l.shown
        );
    }
}
