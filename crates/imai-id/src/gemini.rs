// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The opt-in second opinion from Google's Gemini, with the user's own key. Listed in
//! SECURITY.md. For each photo the offline engine is unsure of, one HTTPS request to one fixed
//! host carries a small JPEG of the subject (made here from pixels, so it holds no metadata),
//! the region and country, the month and the offline guesses. Never the photo itself, its
//! name, its coordinates or the town.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::IdError;
use crate::image::{Box4, Filter, Rgb, crop, resize, square_around};
use crate::second::{Answer, NoAnswer, Question, SecondOpinion, parse};

/// The only host asked.
pub const HOST: &str = "https://generativelanguage.googleapis.com/v1beta/models/";
/// Google's name for its current fast model; Vaanam uses the same.
pub const DEFAULT_MODEL: &str = "gemini-flash-latest";
/// Long side of the picture sent.
pub const SENT_EDGE: usize = 1024;
/// Context around the subject, as a fraction of its size.
const CONTEXT: f64 = 0.35;
const TRIES: u32 = 5;

/// The subject with some surroundings, as a small JPEG. `None` if it cannot be encoded.
pub fn subject_jpeg(img: &Rgb, bbox: Option<Box4>) -> Option<Vec<u8>> {
    let cut = match bbox {
        Some(b) => crop(img, square_around(b, img.width, img.height, CONTEXT, 64.0)),
        None => img.clone(),
    };
    let long = cut.width.max(cut.height);
    let small = if long > SENT_EDGE {
        let side = |v: usize| (v * SENT_EDGE / long).max(1);
        resize(&cut, side(cut.width), side(cut.height), Filter::Bilinear)
    } else {
        cut
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode(
            &small.pixels,
            u32::try_from(small.width).ok()?,
            u32::try_from(small.height).ok()?,
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(out)
}

fn month_name(m: u32) -> Option<&'static str> {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    NAMES.get(usize::try_from(m).ok()?.checked_sub(1)?).copied()
}

/// The words sent with the picture.
pub fn prompt(q: &Question) -> String {
    use std::fmt::Write as _;
    let mut s = String::from(
        "You are an expert field naturalist naming the main subject of a wildlife photo.\n",
    );
    let when = q.month.and_then(month_name);
    match (&q.place, when) {
        (Some(p), Some(m)) => {
            let _ = writeln!(s, "It was taken in {p} in {m}.");
        }
        (Some(p), None) => {
            let _ = writeln!(s, "It was taken in {p}.");
        }
        (None, Some(m)) => {
            let _ = writeln!(s, "It was taken in {m}.");
        }
        (None, None) => {}
    }
    if !q.hints.is_empty() {
        let _ = writeln!(
            s,
            "A smaller model was unsure; its guesses, which may all be wrong: {}. Judge from the photo.",
            q.hints.join("; ")
        );
    }
    s.push_str(
        "Reply with one JSON object and nothing else:\n\
         {\"kind\": \"bird\" | \"mammal\" | \"reptile\" | \"amphibian\" | \"butterfly\" | \"insect\" | \"other animal\" | \"no animal\",\n\
         \"order\": \"scientific order, for insects other than butterflies, else empty\",\n\
         \"common_name\": \"English name of the species, or empty\",\n\
         \"scientific_name\": \"Genus species, or empty\",\n\
         \"confidence\": number from 0 to 1 that the species is right,\n\
         \"alternatives\": [up to 2 other likely species, each {\"common_name\", \"scientific_name\", \"confidence\"}]}\n\
         For insects other than butterflies give the order and leave the species empty. Be honest about doubt: if \
         look-alike species cannot be told apart in this photo, or the subject is too small, blurred or hidden, give \
         a low confidence.",
    );
    s
}

/// Gemini, asked with the user's own key.
pub struct Gemini {
    agent: ureq::Agent,
    key: String,
    model: String,
    /// Too many requests: everyone waits until then.
    pause: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for Gemini {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the key.
        f.debug_struct("Gemini")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

/// A model name that can only be a model name: it becomes part of the address.
fn is_model_name(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 80
        && m.starts_with(|c: char| c.is_ascii_lowercase())
        && m.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

impl Gemini {
    /// Ready to ask.
    ///
    /// # Errors
    /// [`IdError::Network`] if the key or the model name cannot be one.
    pub fn new(key: &str, model: &str) -> Result<Self, IdError> {
        let key = key.trim();
        if key.is_empty() || key.len() > 200 || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(IdError::Network("that is not a Gemini API key".into()));
        }
        if !is_model_name(model) {
            return Err(IdError::Network(format!("{model:?} is not a model name")));
        }
        Ok(Self {
            agent: crate::download::agent(Duration::from_mins(2)),
            key: key.to_owned(),
            model: model.to_owned(),
            pause: Mutex::new(None),
        })
    }

    fn wait(&self) {
        let until = self.pause.lock().ok().and_then(|p| *p);
        if let Some(left) = until.and_then(|t| t.checked_duration_since(Instant::now())) {
            std::thread::sleep(left);
        }
    }

    fn hold(&self, d: Duration) {
        if let Ok(mut p) = self.pause.lock() {
            let t = Instant::now() + d;
            *p = Some(p.map_or(t, |old| old.max(t)));
        }
    }

    fn body(q: &Question) -> Value {
        json!({
            "contents": [{"parts": [
                {"inline_data": {
                    "mime_type": "image/jpeg",
                    "data": base64::engine::general_purpose::STANDARD.encode(&q.jpeg)
                }},
                {"text": prompt(q)}
            ]}],
            "generationConfig": {"responseMimeType": "application/json"}
        })
    }

    fn post(&self, body: &[u8]) -> Result<(u16, String), String> {
        let url = format!("{HOST}{}:generateContent", self.model);
        let mut r = self
            .agent
            .post(&url)
            .header("x-goog-api-key", &self.key)
            .header("content-type", "application/json")
            .send(body)
            .map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let text = r
            .body_mut()
            .with_config()
            .limit(4 << 20)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        Ok((status, text))
    }
}

/// What a reply means.
#[derive(Debug, PartialEq)]
enum Reply {
    Answer(Answer),
    /// Ask again after this long.
    Later(Duration),
    No(NoAnswer),
}

/// Google's own words for an error, without anything long.
fn message(v: &Value) -> String {
    v.pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("no reason given")
        .chars()
        .take(160)
        .collect()
}

fn read_reply(status: u16, text: &str, back_off: Duration) -> Reply {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    match status {
        200 => {
            // Thinking models may put their thoughts first; the answer is what is not a thought.
            let said: String = v
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect();
            match parse(&said) {
                Some(a) => Reply::Answer(a),
                None => Reply::No(NoAnswer::Failed("the reply could not be read".into())),
            }
        }
        429 => {
            let whole = text.to_lowercase();
            if ["perday", "per day", "limit: 0"]
                .iter()
                .any(|w| whole.contains(w))
            {
                return Reply::No(NoAnswer::QuotaUsedUp);
            }
            let asked = v
                .pointer("/error/details")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| {
                    d.get("retryDelay")?
                        .as_str()?
                        .strip_suffix('s')?
                        .parse::<f64>()
                        .ok()
                })
                .find(|s| s.is_finite() && *s >= 0.0)
                .map(|s| Duration::from_secs_f64(s.min(120.0) + 1.0));
            Reply::Later(asked.unwrap_or(back_off).max(back_off))
        }
        500..=599 => Reply::Later(back_off),
        // A picture Google will not look at is that photo's problem; a bad key is everyone's.
        400 if !message(&v).to_lowercase().contains("api key") => {
            Reply::No(NoAnswer::Failed(message(&v)))
        }
        _ => Reply::No(NoAnswer::Refused(message(&v))),
    }
}

impl SecondOpinion for Gemini {
    fn ask(&self, q: &Question) -> Result<Answer, NoAnswer> {
        let body = Self::body(q).to_string();
        let mut back_off = Duration::from_secs(3);
        let mut last = String::new();
        for _ in 0..TRIES {
            self.wait();
            let reply = match self.post(body.as_bytes()) {
                Ok((status, text)) => {
                    last = format!("the service answered {status}");
                    read_reply(status, &text, back_off)
                }
                Err(e) => {
                    last = e;
                    Reply::Later(back_off)
                }
            };
            match reply {
                Reply::Answer(a) => return Ok(a),
                Reply::No(n) => return Err(n),
                Reply::Later(d) => self.hold(d),
            }
            back_off = (back_off * 2).min(Duration::from_mins(1));
        }
        Err(NoAnswer::Failed(last))
    }

    fn name(&self) -> &'static str {
        "Gemini"
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(3);

    #[test]
    fn the_key_and_model_cannot_change_the_address_or_be_printed() {
        assert!(Gemini::new("", DEFAULT_MODEL).is_err());
        assert!(Gemini::new("a b", DEFAULT_MODEL).is_err());
        for bad in ["", "../x", "a/b", "x?y", "x:z", "A", "-a"] {
            assert!(Gemini::new("k3y", bad).is_err(), "{bad}");
        }
        let g = Gemini::new(" s3cret ", DEFAULT_MODEL).unwrap();
        assert!(!format!("{g:?}").contains("s3cret"));
    }

    #[test]
    fn the_picture_sent_is_small_cropped_and_bare() {
        let img = Rgb::filled(3000, 2000, [90, 120, 60]);
        let j = subject_jpeg(&img, Some((0.0, 0.0, 1500.0, 1200.0))).unwrap();
        assert_eq!(j[..2], [0xFF, 0xD8]);
        assert!(!j.windows(4).any(|w| w == b"Exif"));
        let back = image::load_from_memory(&j).unwrap();
        assert_eq!(back.width().max(back.height()), 1024);
        let tiny = subject_jpeg(&img, Some((10.0, 10.0, 90.0, 90.0))).unwrap();
        assert!(
            image::load_from_memory(&tiny).unwrap().width() < 200,
            "never enlarged"
        );
    }

    #[test]
    fn the_question_carries_place_month_and_guesses() {
        let p = prompt(&Question {
            jpeg: Vec::new(),
            place: Some("Tamil Nadu, India".into()),
            month: Some(12),
            hints: vec!["Shikra (Tachyspiza badia)".into()],
        });
        assert!(p.contains("taken in Tamil Nadu, India in December"));
        assert!(p.contains("Shikra (Tachyspiza badia)"));
        assert!(!prompt(&Question::default()).contains("taken in"));
        assert_eq!(month_name(0), None);
        assert_eq!(month_name(13), None);
    }

    #[test]
    fn replies_mean_what_they_should() {
        let ok = json!({"candidates": [{"content": {"parts": [
            {"text": "{\"kind\": \"mammal\"}", "thought": true},
            {"text": "{\"kind\": \"bird\", \"common_name\": \"Shikra\", \"confidence\": 0.9}"}
        ]}}]})
        .to_string();
        match read_reply(200, &ok, WAIT) {
            Reply::Answer(a) => assert_eq!((a.kind.as_str(), a.species.len()), ("bird", 1)),
            r => panic!("{r:?}"),
        }
        assert!(matches!(
            read_reply(200, "{}", WAIT),
            Reply::No(NoAnswer::Failed(_))
        ));
        let busy = r#"{"error": {"details": [{"retryDelay": "37s"}]}}"#;
        assert_eq!(
            read_reply(429, busy, WAIT),
            Reply::Later(Duration::from_secs(38))
        );
        let day = r#"{"error": {"message": "Quota exceeded: GenerateRequestsPerDayPerProject"}}"#;
        assert_eq!(read_reply(429, day, WAIT), Reply::No(NoAnswer::QuotaUsedUp));
        assert_eq!(read_reply(503, "", WAIT), Reply::Later(WAIT));
        let key = r#"{"error": {"message": "API key not valid."}}"#;
        assert!(matches!(
            read_reply(400, key, WAIT),
            Reply::No(NoAnswer::Refused(_))
        ));
        assert!(matches!(
            read_reply(403, "", WAIT),
            Reply::No(NoAnswer::Refused(_))
        ));
        assert!(matches!(
            read_reply(
                400,
                r#"{"error": {"message": "Unable to process input image"}}"#,
                WAIT
            ),
            Reply::No(NoAnswer::Failed(_))
        ));
    }
}
