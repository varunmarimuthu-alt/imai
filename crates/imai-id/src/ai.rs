// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The opt-in second opinion from an AI of the user's choice: a company's service with the
//! user's own key, open models hosted by someone, or an open model on this computer (Ollama, LM
//! Studio, llama.cpp), where nothing leaves it. Listed in SECURITY.md. For each photo the
//! offline engine is unsure of, one request to the one service chosen carries a small JPEG of
//! the subject (made here from pixels, so it holds no metadata), the region and country, the
//! month and the offline guesses. Never the photo itself, its name, its coordinates or the town.
//!
//! Three request forms cover them all: Google's, Anthropic's, and the `chat/completions` form
//! `OpenAI` began and nearly everyone else, open models included, now speaks.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::IdError;
use crate::image::{Box4, Filter, Rgb, crop, resize, square_around};
use crate::second::{Answer, NoAnswer, Question, SecondOpinion, parse};

/// Long side of the picture sent.
pub const SENT_EDGE: usize = 1024;
/// Context around the subject, as a fraction of its size.
const CONTEXT: f64 = 0.35;
const TRIES: u32 = 5;
const TRIES_WHEN_DOWN: u32 = 3;

/// How a service is spoken to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Google's `generateContent`.
    Gemini,
    /// Anthropic's `messages`.
    Anthropic,
    /// `chat/completions`.
    Chat,
}

/// A service Imai knows the address of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Service {
    /// What the user types.
    pub key: &'static str,
    /// What the user sees.
    pub name: &'static str,
    /// Where it is.
    pub base: &'static str,
    /// How it is spoken to.
    pub form: Form,
    /// The environment variable its key is usually kept in (empty: none needed).
    pub key_variable: &'static str,
    /// A model that sees pictures, or empty when the user must choose.
    pub model: &'static str,
    /// In a few words.
    pub about: &'static str,
}

/// The services Imai knows. Any other that speaks the `chat/completions` form works by address.
pub const SERVICES: &[Service] = &[
    Service {
        key: "gemini",
        name: "Google Gemini",
        base: "https://generativelanguage.googleapis.com/v1beta",
        form: Form::Gemini,
        key_variable: "GEMINI_API_KEY",
        model: "gemini-flash-latest",
        about: "Google",
    },
    Service {
        key: "claude",
        name: "Claude",
        base: "https://api.anthropic.com/v1",
        form: Form::Anthropic,
        key_variable: "ANTHROPIC_API_KEY",
        model: "claude-haiku-5-5",
        about: "Anthropic",
    },
    Service {
        key: "openai",
        name: "OpenAI",
        base: "https://api.openai.com/v1",
        form: Form::Chat,
        key_variable: "OPENAI_API_KEY",
        model: "chat-latest",
        about: "OpenAI (ChatGPT's models)",
    },
    Service {
        key: "mistral",
        name: "Mistral",
        base: "https://api.mistral.ai/v1",
        form: Form::Chat,
        key_variable: "MISTRAL_API_KEY",
        model: "mistral-small-latest",
        about: "Mistral",
    },
    Service {
        key: "grok",
        name: "Grok",
        base: "https://api.x.ai/v1",
        form: Form::Chat,
        key_variable: "XAI_API_KEY",
        model: "",
        about: "xAI",
    },
    Service {
        key: "openrouter",
        name: "OpenRouter",
        base: "https://openrouter.ai/api/v1",
        form: Form::Chat,
        key_variable: "OPENROUTER_API_KEY",
        model: "qwen/qwen3-vl-32b-instruct",
        about: "one key for hundreds of models, open ones included",
    },
    Service {
        key: "deepinfra",
        name: "DeepInfra",
        base: "https://api.deepinfra.com/v1/openai",
        form: Form::Chat,
        key_variable: "DEEPINFRA_API_KEY",
        model: "Qwen/Qwen3-VL-235B-A22B-Instruct",
        about: "open models, hosted",
    },
    Service {
        key: "together",
        name: "Together",
        base: "https://api.together.ai/v1",
        form: Form::Chat,
        key_variable: "TOGETHER_API_KEY",
        model: "",
        about: "open models, hosted",
    },
    Service {
        key: "groq",
        name: "Groq",
        base: "https://api.groq.com/openai/v1",
        form: Form::Chat,
        key_variable: "GROQ_API_KEY",
        model: "",
        about: "open models, hosted",
    },
    Service {
        key: "ollama",
        name: "Ollama",
        // Ollama listens there only, and "localhost" may mean another address first.
        base: "http://127.0.0.1:11434/v1",
        form: Form::Chat,
        key_variable: "",
        // The kind that answers at once instead of thinking aloud for minutes first.
        model: "qwen3-vl:8b-instruct",
        about: "open models on this computer",
    },
    Service {
        key: "lmstudio",
        name: "LM Studio",
        base: "http://localhost:1234/v1",
        form: Form::Chat,
        key_variable: "",
        model: "",
        about: "open models on this computer",
    },
    Service {
        key: "llamacpp",
        name: "llama.cpp",
        base: "http://localhost:8080/v1",
        form: Form::Chat,
        key_variable: "",
        model: "default",
        about: "open models on this computer",
    },
];

/// A key that works for whichever service is chosen, for those without a variable of their own.
pub const ANY_KEY_VARIABLE: &str = "IMAI_AI_KEY";

/// A known service by the name the user types.
pub fn service(key: &str) -> Option<&'static Service> {
    let k = key.trim().to_lowercase();
    SERVICES.iter().find(|s| s.key == k)
}

/// The subject with some surroundings, at most [`SENT_EDGE`] on its long side.
pub fn subject(img: &Rgb, bbox: Option<Box4>) -> Rgb {
    let cut = match bbox {
        Some(b) => crop(img, square_around(b, img.width, img.height, CONTEXT, 64.0)),
        None => img.clone(),
    };
    let long = cut.width.max(cut.height);
    if long > SENT_EDGE {
        let side = |v: usize| (v * SENT_EDGE / long).max(1);
        resize(&cut, side(cut.width), side(cut.height), Filter::Bilinear)
    } else {
        cut
    }
}

/// The subject with some surroundings, as a small JPEG. `None` if it cannot be encoded.
pub fn subject_jpeg(img: &Rgb, bbox: Option<Box4>) -> Option<Vec<u8>> {
    let small = subject(img, bbox);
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

/// The question for the user to paste, with the picture, into an AI app of their own. The answer
/// is for people, but names the species so that Imai can find them in it.
pub fn question_to_paste(place: Option<&str>, month: Option<u32>) -> String {
    let taken = match (place, month.and_then(month_name)) {
        (Some(p), Some(m)) => format!(" It was taken in {p} in {m}."),
        (Some(p), None) => format!(" It was taken in {p}."),
        (None, Some(m)) => format!(" It was taken in {m}."),
        (None, None) => String::new(),
    };
    format!(
        "Which species is the main animal in this wildlife photo?{taken} Give the 3 most likely \
         species, the likeliest first, one a line: English name (scientific name), how sure you \
         are in per cent, and what in the photo tells it from the others. If look-alikes cannot \
         be told apart here, say so."
    )
}

/// The host of an address, and whether it is this computer. Only `https://`, or `http://` to
/// this computer, with nothing hidden in it.
fn check_address(base: &str) -> Result<bool, IdError> {
    let bad = |why: &str| Err(IdError::Network(format!("{base:?}: {why}")));
    let (secure, rest) = if let Some(r) = base.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = base.strip_prefix("http://") {
        (false, r)
    } else {
        return bad("the address must start with https://");
    };
    if !rest
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._/:[]".contains(&b))
        || rest.contains("..")
    {
        return bad("not a plain address");
    }
    let host_port = rest.split('/').next().unwrap_or_default();
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        host_port.split(':').next().unwrap_or_default()
    };
    if host.is_empty() {
        return bad("no host");
    }
    let here = matches!(host, "localhost" | "127.0.0.1" | "::1");
    if !secure && !here {
        return bad("without https:// the photos and the key could be read on the way");
    }
    Ok(here)
}

/// A model name: "gemini-flash-latest", "Qwen/Qwen3-VL-235B", "qwen3-vl:8b".
fn is_model_name(m: &str, form: Form) -> bool {
    // Google's goes into the address, so it may hold nothing that means something there.
    let extra: &[u8] = if form == Form::Gemini {
        b"-._"
    } else {
        b"-._:/@+"
    };
    !m.is_empty()
        && m.len() <= 160
        && m.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !m.contains("..")
        && m.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

/// An AI, ready to ask.
pub struct Ai {
    agent: ureq::Agent,
    name: String,
    base: String,
    form: Form,
    key: Option<String>,
    model: String,
    here: bool,
    /// Too many requests: everyone waits until then.
    pause: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for Ai {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the key.
        f.debug_struct("Ai")
            .field("name", &self.name)
            .field("base", &self.base)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

fn agent(here: bool) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let c = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(!here)
        // Refusals are read, not thrown away; and the key follows no redirect.
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(30)))
        // A model on this computer may think for minutes.
        .timeout_recv_response(Some(Duration::from_mins(if here { 10 } else { 2 })))
        .user_agent("Imai (github.com/varunmarimuthu-alt/imai)");
    if here { c.proxy(None) } else { c }.build().new_agent()
}

impl Ai {
    /// A known service. `model`: another than its usual one; `base`: another address for it.
    ///
    /// # Errors
    /// [`IdError::Network`] if the key is missing or no key, or the model or address is not one.
    pub fn new(
        s: &Service,
        base: Option<&str>,
        key: Option<&str>,
        model: Option<&str>,
    ) -> Result<Self, IdError> {
        if s.key_variable.is_empty() || base.is_some() || key.is_some_and(|k| !k.trim().is_empty())
        {
            Self::build(
                s.name,
                base.unwrap_or(s.base),
                s.form,
                key,
                model.unwrap_or(s.model),
            )
        } else {
            Err(IdError::Network(format!(
                "{} needs your own key, in the {} or {ANY_KEY_VARIABLE} environment variable",
                s.name, s.key_variable
            )))
        }
    }

    /// Any other service that speaks the `chat/completions` form, by its address.
    ///
    /// # Errors
    /// As [`Ai::new`].
    pub fn at(base: &str, key: Option<&str>, model: Option<&str>) -> Result<Self, IdError> {
        Self::build("the AI", base, Form::Chat, key, model.unwrap_or_default())
    }

    fn build(
        name: &str,
        base: &str,
        form: Form,
        key: Option<&str>,
        model: &str,
    ) -> Result<Self, IdError> {
        let base = base.trim().trim_end_matches('/');
        let here = check_address(base)?;
        let key = key.map(str::trim).filter(|k| !k.is_empty());
        if key.is_some_and(|k| k.len() > 400 || !k.bytes().all(|b| b.is_ascii_graphic())) {
            return Err(IdError::Network("that is not an API key".into()));
        }
        if !model.is_empty() && !is_model_name(model, form) {
            return Err(IdError::Network(format!("{model:?} is not a model name")));
        }
        Ok(Self {
            agent: agent(here),
            name: name.to_owned(),
            base: base.to_owned(),
            form,
            key: key.map(str::to_owned),
            model: model.to_owned(),
            here,
            pause: Mutex::new(None),
        })
    }

    /// The model asked (empty when none was chosen: asking then fails).
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Whether everything stays on this computer. Ollama passes models named "…cloud" on to
    /// its own servers, so those do not count.
    pub fn stays_here(&self) -> bool {
        self.here && !self.model.ends_with("cloud")
    }

    /// Its address, for the user.
    pub fn address(&self) -> &str {
        &self.base
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = Vec::new();
        if self.form == Form::Anthropic {
            h.push(("anthropic-version", "2023-06-01".to_owned()));
        }
        if let Some(k) = &self.key {
            h.push(match self.form {
                Form::Gemini => ("x-goog-api-key", k.clone()),
                Form::Anthropic => ("x-api-key", k.clone()),
                Form::Chat => ("authorization", format!("Bearer {k}")),
            });
        }
        h
    }

    fn url(&self) -> String {
        match self.form {
            Form::Gemini => format!("{}/models/{}:generateContent", self.base, self.model),
            Form::Anthropic => format!("{}/messages", self.base),
            Form::Chat => format!("{}/chat/completions", self.base),
        }
    }

    fn body(&self, q: &Question) -> Value {
        let picture = base64::engine::general_purpose::STANDARD.encode(&q.jpeg);
        let words = prompt(q);
        match self.form {
            Form::Gemini => json!({
                "contents": [{"parts": [
                    {"inline_data": {"mime_type": "image/jpeg", "data": picture}},
                    {"text": words}
                ]}],
                "generationConfig": {"responseMimeType": "application/json"}
            }),
            Form::Anthropic => json!({
                "model": self.model,
                "max_tokens": 1500,
                "messages": [{"role": "user", "content": [
                    {"type": "image", "source":
                        {"type": "base64", "media_type": "image/jpeg", "data": picture}},
                    {"type": "text", "text": words}
                ]}]
            }),
            // Only what every service understands: no limits or modes some of them refuse.
            Form::Chat => json!({
                "model": self.model,
                "messages": [{"role": "user", "content": [
                    {"type": "text", "text": words},
                    {"type": "image_url", "image_url":
                        {"url": format!("data:image/jpeg;base64,{picture}")}}
                ]}]
            }),
        }
    }

    fn send(&self, body: &[u8]) -> Result<Heard, String> {
        let mut r = self
            .agent
            .post(self.url())
            .header("content-type", "application/json");
        for (k, v) in self.headers() {
            r = r.header(k, v);
        }
        Heard::read(r.send(body).map_err(|e| e.to_string())?)
    }

    /// The models the service offers, by name, for the user to choose from. Not all see
    /// pictures; the services do not agree on how to say which do.
    ///
    /// # Errors
    /// [`IdError::Network`] with the service's own words.
    pub fn models(&self) -> Result<Vec<String>, IdError> {
        let page = if self.form == Form::Chat {
            ""
        } else {
            "?pageSize=1000"
        };
        let page = if self.form == Form::Anthropic {
            "?limit=1000"
        } else {
            page
        };
        let mut r = self.agent.get(format!("{}/models{page}", self.base));
        for (k, v) in self.headers() {
            r = r.header(k, v);
        }
        let heard = r
            .call()
            .map_err(|e| e.to_string())
            .and_then(Heard::read)
            .map_err(|e| IdError::Network(format!("{}: {e}", self.name)))?;
        let v = heard.json();
        if heard.status != 200 {
            return Err(IdError::Network(format!(
                "{} answered {}: {}",
                self.name,
                heard.status,
                message(&v)
            )));
        }
        // Together sends the list bare; the others wrap it.
        let list = ["data", "models"]
            .iter()
            .find_map(|k| v.get(k).and_then(Value::as_array))
            .or_else(|| v.as_array());
        let mut names: Vec<String> = list
            .into_iter()
            .flatten()
            .filter(|m| {
                m.get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .is_none_or(|a| a.iter().any(|x| x == "generateContent"))
            })
            .filter_map(|m| m.get("id").or_else(|| m.get("name"))?.as_str())
            .map(|n| n.trim_start_matches("models/").to_owned())
            .filter(|n| is_model_name(n, self.form))
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// Has Ollama, on this computer, download the model chosen. `seen` hears how many bytes are
    /// there and how many there will be, as far as known. A download that is stopped goes on
    /// where it was the next time.
    ///
    /// # Errors
    /// [`IdError::Network`] with Ollama's own words, or "stopped".
    pub fn pull(&self, stop: &AtomicBool, seen: &mut dyn FnMut(u64, u64)) -> Result<(), IdError> {
        use std::io::BufRead as _;
        let bad = |why: String| IdError::Network(format!("{}: {why}", self.name));
        if !self.stays_here() {
            return Err(bad("models are only downloaded to this computer".into()));
        }
        let root = self.base.trim_end_matches("/v1");
        let r = self
            .agent
            .post(format!("{root}/api/pull"))
            .header("content-type", "application/json")
            .send(json!({"model": self.model, "stream": true}).to_string())
            .map_err(|e| bad(e.to_string()))?;
        if r.status().as_u16() != 200 {
            let h = Heard::read(r).map_err(&bad)?;
            return Err(bad(message(&h.json())));
        }
        // A model comes in several parts, each with its own size.
        let mut parts = std::collections::BTreeMap::<String, (u64, u64)>::new();
        for line in std::io::BufReader::new(r.into_body().into_reader()).lines() {
            if stop.load(Ordering::Relaxed) {
                return Err(bad("stopped".into()));
            }
            let line = line.map_err(|e| bad(e.to_string()))?;
            let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            if v.get("error").is_some() {
                return Err(bad(message(&v)));
            }
            if v.get("status").and_then(Value::as_str) == Some("success") {
                return Ok(());
            }
            let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
            if let Some(d) = v.get("digest").and_then(Value::as_str) {
                parts.insert(d.to_owned(), (n("completed"), n("total")));
                let sum = parts.values().fold((0, 0), |s, p| (s.0 + p.0, s.1 + p.1));
                seen(sum.0, sum.1);
            }
        }
        Err(bad("the download ended early".into()))
    }

    /// Waits out a pause, in short naps so that a stop is noticed.
    fn wait(&self, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            let until = self.pause.lock().ok().and_then(|p| *p);
            let Some(left) = until.and_then(|t| t.checked_duration_since(Instant::now())) else {
                return;
            };
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }

    fn hold(&self, d: Duration) {
        if let Ok(mut p) = self.pause.lock() {
            let t = Instant::now() + d;
            *p = Some(p.map_or(t, |old| old.max(t)));
        }
    }
}

/// A reply as it came.
struct Heard {
    status: u16,
    retry_after: Option<f64>,
    text: String,
}

impl Heard {
    fn read(mut r: ureq::http::Response<ureq::Body>) -> Result<Self, String> {
        let status = r.status().as_u16();
        let retry_after = r
            .headers()
            .get("retry-after")
            .and_then(|h| h.to_str().ok()?.trim().parse().ok());
        let text = r
            .body_mut()
            .with_config()
            .limit(8 << 20)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            status,
            retry_after,
            text,
        })
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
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

/// The service's own words for an error, without anything long.
fn message(v: &Value) -> String {
    // Google may wrap its error in a list.
    let v = v.get(0).unwrap_or(v);
    ["/error/message", "/error", "/message", "/detail"]
        .iter()
        .find_map(|p| v.pointer(p).and_then(Value::as_str))
        .unwrap_or("no reason given")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect()
}

/// The model's words, without its thoughts.
fn said(form: Form, v: &Value) -> String {
    let texts = |v: Option<&Value>| -> String {
        match v {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect(),
            _ => String::new(),
        }
    };
    let s = texts(v.pointer(match form {
        Form::Gemini => "/candidates/0/content/parts",
        Form::Anthropic => "/content",
        Form::Chat => "/choices/0/message/content",
    }));
    // Open models often think aloud first.
    match s.rfind("</think>") {
        Some(i) => s[i + "</think>".len()..].to_owned(),
        None => s,
    }
}

fn understand(form: Form, h: &Heard, back_off: Duration) -> Reply {
    let v = h.json();
    let words = message(&v);
    let low = h.text.to_lowercase();
    let about = |w: &[&str]| w.iter().any(|w| low.contains(w));
    match h.status {
        200 => match parse(&said(form, &v)) {
            Some(a) => Reply::Answer(a),
            None => Reply::No(NoAnswer::Failed("the reply could not be read".into())),
        },
        429 => {
            if about(&[
                "perday",
                "per day",
                "per-day",
                "limit: 0",
                "insufficient_quota",
                "free-models-per-day",
            ]) {
                return Reply::No(NoAnswer::QuotaUsedUp);
            }
            let google = v
                .pointer("/error/details")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find_map(|d| {
                    d.get("retryDelay")?
                        .as_str()?
                        .strip_suffix('s')?
                        .parse::<f64>()
                        .ok()
                });
            let asked = h
                .retry_after
                .or(google)
                .filter(|s| s.is_finite() && *s >= 0.0)
                .map(|s| Duration::from_secs_f64(s.min(120.0) + 1.0));
            Reply::Later(asked.unwrap_or(back_off).max(back_off))
        }
        408 | 500..=599 => Reply::Later(back_off),
        // A picture it will not look at is that photo's problem; a bad key or an empty purse is
        // everyone's.
        400 | 413 | 422 if !about(&["api key", "api_key", "credit balance"]) => {
            Reply::No(NoAnswer::Failed(words))
        }
        300..=399 => Reply::No(NoAnswer::Refused("it has moved to another address".into())),
        _ => Reply::No(NoAnswer::Refused(words)),
    }
}

impl SecondOpinion for Ai {
    fn ask(&self, q: &Question, stop: &AtomicBool) -> Result<Answer, NoAnswer> {
        if self.model.is_empty() {
            return Err(NoAnswer::Refused("no model was chosen".into()));
        }
        let body = self.body(q).to_string();
        let mut back_off = Duration::from_secs(3);
        let mut last = String::new();
        for tried in 1..=TRIES {
            // Too many requests pass with patience; a service that is down seldom does.
            let mut patience = TRIES_WHEN_DOWN;
            self.wait(stop);
            if stop.load(Ordering::Relaxed) {
                return Err(NoAnswer::Failed("stopped".into()));
            }
            let reply = match self.send(body.as_bytes()) {
                Ok(h) => {
                    last = format!("it answered {}", h.status);
                    if h.status == 429 {
                        patience = TRIES;
                    }
                    understand(self.form, &h, back_off)
                }
                // A program on this computer that is not running will not start by waiting.
                Err(e) if self.here => {
                    return Err(NoAnswer::Refused(format!(
                        "nothing answers at {}; is it running? ({e})",
                        self.base
                    )));
                }
                Err(e) => {
                    last = e;
                    Reply::Later(back_off)
                }
            };
            match reply {
                Reply::Answer(a) => return Ok(a),
                Reply::No(n) => return Err(n),
                Reply::Later(_) if tried >= patience => break,
                Reply::Later(d) => self.hold(d),
            }
            back_off = (back_off * 2).min(Duration::from_mins(1));
        }
        Err(NoAnswer::Failed(last))
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn settles(&self) -> bool {
        !self.stays_here()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};

    use super::*;

    const WAIT: Duration = Duration::from_secs(3);
    static GO_ON: AtomicBool = AtomicBool::new(false);
    const BIRD: &str = "{\"kind\": \"bird\", \"common_name\": \"Shikra\", \"confidence\": 0.9}";

    fn heard(status: u16, text: &str) -> Heard {
        Heard {
            status,
            retry_after: None,
            text: text.into(),
        }
    }

    fn question() -> Question {
        Question {
            jpeg: vec![0xFF, 0xD8],
            place: Some("Tamil Nadu, India".into()),
            month: Some(12),
            hints: vec!["Shikra (Tachyspiza badia)".into()],
        }
    }

    /// A service on this computer that gives these replies in turn, and keeps what it was sent.
    fn serve(
        replies: Vec<(u16, &'static str, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let mut sent = Vec::new();
            for (status, extra, body) in replies {
                let (s, _) = l.accept().unwrap();
                let mut r = BufReader::new(s);
                let mut all = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    all += &line;
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut b = vec![0; length];
                r.read_exact(&mut b).unwrap();
                sent.push(all + &String::from_utf8(b).unwrap());
                let len = body.len();
                write!(
                    r.get_mut(),
                    "HTTP/1.1 {status} X\r\ncontent-length: {len}\r\n{extra}connection: close\r\n\r\n{body}"
                )
                .unwrap();
            }
            sent
        });
        (base, t)
    }

    #[test]
    fn every_form_is_spoken_over_a_real_connection() {
        for (key, reply, header, path) in [
            (
                "gemini",
                json!({"candidates": [{"content": {"parts": [
                    {"text": "{\"kind\": \"mammal\"}", "thought": true}, {"text": BIRD}]}}]}),
                "x-goog-api-key: k3y",
                "POST /v1/models/gemini-flash-latest:generateContent ",
            ),
            (
                "claude",
                json!({"content": [{"type": "text", "text": BIRD}]}),
                "x-api-key: k3y",
                "POST /v1/messages ",
            ),
            (
                "openai",
                json!({"choices": [{"message": {"content": BIRD}}]}),
                "authorization: bearer k3y",
                "POST /v1/chat/completions ",
            ),
            (
                "ollama",
                json!({"choices": [{"message": {"content":
                    format!("<think>{{perhaps}} a kite?</think>\n```json\n{BIRD}\n```")}}]}),
                "authorization: bearer k3y",
                "POST /v1/chat/completions ",
            ),
        ] {
            let (base, t) = serve(vec![(200, "", reply.to_string())]);
            let ai = Ai::new(service(key).unwrap(), Some(&base), Some("k3y"), None).unwrap();
            let a = ai.ask(&question(), &GO_ON).unwrap();
            assert_eq!((a.kind.as_str(), a.species.len()), ("bird", 1), "{key}");
            let sent = t.join().unwrap().remove(0);
            assert!(sent.starts_with(path), "{key}: {sent}");
            assert!(sent.to_lowercase().contains(header), "{key}: {sent}");
            assert!(sent.contains("/9g="), "{key}: the picture");
            assert!(sent.contains("Tamil Nadu, India in December"), "{key}");
        }
    }

    #[test]
    fn ollama_downloads_a_model_and_says_how_far_it_is() {
        let lines = [
            r#"{"status":"pulling manifest"}"#,
            r#"{"status":"pulling a","digest":"sha256:a","total":100,"completed":40}"#,
            r#"{"status":"pulling b","digest":"sha256:b","total":10}"#,
            r#"{"status":"pulling a","digest":"sha256:a","total":100,"completed":100}"#,
        ];
        let of = |last: &str| format!("{}\n{last}\n", lines.join("\n"));
        let (base, t) = serve(vec![
            (200, "", of(r#"{"status":"success"}"#)),
            (200, "", of(r#"{"error":"no space left on device"}"#)),
            (200, "", of("")),
            (500, "", r#"{"error":"no such model"}"#.into()),
            (200, "", of(r#"{"status":"success"}"#)),
        ]);
        let ai = |model| Ai::new(service("ollama").unwrap(), Some(&base), None, model).unwrap();
        let mut seen = Vec::new();
        ai(None)
            .pull(&GO_ON, &mut |a, b| seen.push((a, b)))
            .unwrap();
        assert_eq!(seen, [(40, 100), (40, 110), (100, 110)]);
        for why in ["no space left", "ended early", "no such model"] {
            let e = ai(None).pull(&GO_ON, &mut |_, _| ()).unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        }
        let e = ai(None).pull(&AtomicBool::new(true), &mut |_, _| ());
        assert!(e.unwrap_err().to_string().contains("stopped"));
        let sent = t.join().unwrap().remove(0);
        assert!(sent.starts_with("POST /api/pull "), "{sent}");
        assert!(sent.contains("qwen3-vl:8b-instruct"), "{sent}");
        // Ollama would not download those, but run them on its own servers.
        assert!(ai(Some("x-cloud")).pull(&GO_ON, &mut |_, _| ()).is_err());
    }

    /// A real Ollama with a small model (`IMAI_TEST_OLLAMA` names it): downloads it and asks
    /// about the photo in `IMAI_TEST_PHOTO`.
    #[test]
    #[ignore = "needs Ollama"]
    fn a_real_ollama_answers() {
        let model = std::env::var("IMAI_TEST_OLLAMA").unwrap();
        let photo = crate::photo::load(std::path::Path::new(
            &std::env::var("IMAI_TEST_PHOTO").unwrap(),
        ))
        .unwrap();
        let ai = Ai::new(service("ollama").unwrap(), None, None, Some(&model)).unwrap();
        let mut last = (0, 0);
        ai.pull(&GO_ON, &mut |a, b| last = (a, b)).unwrap();
        println!("downloaded {last:?}; there now: {:?}", ai.models().unwrap());
        let q = Question {
            jpeg: subject_jpeg(&photo.pixels, None).unwrap(),
            ..question()
        };
        let began = Instant::now();
        let a = ai.ask(&q, &GO_ON).unwrap();
        println!("{:.0} s: {a:?}", began.elapsed().as_secs_f32());
        assert_ne!(a.species.len(), 0);
    }

    #[test]
    fn the_question_to_paste_says_no_more_than_the_one_sent() {
        let q = question_to_paste(Some("Tamil Nadu, India"), Some(12));
        assert!(
            q.contains("taken in Tamil Nadu, India in December. Give"),
            "{q}"
        );
        assert!(question_to_paste(None, None).contains("photo? Give"));
    }

    #[test]
    fn refusals_are_told_apart_over_a_real_connection() {
        let err = |m: &str| json!({"error": {"message": m}}).to_string();
        for (status, extra, body, want) in [
            (401, "", err("Incorrect API key provided"), "refused"),
            (404, "", err("model not found"), "refused"),
            (400, "", err("API key not valid."), "refused"),
            (400, "", err("Your credit balance is too low"), "refused"),
            (
                302,
                "location: http://127.0.0.1:9/\r\n",
                String::new(),
                "refused",
            ),
            (429, "", err("insufficient_quota"), "quota"),
            (400, "", err("Unable to process input image"), "failed"),
            (200, "", "{}".into(), "failed"),
        ] {
            let shown = body.clone();
            let (base, t) = serve(vec![(status, extra, body)]);
            let ai = Ai::at(&base, Some("k"), Some("m")).unwrap();
            let e = ai.ask(&question(), &GO_ON).unwrap_err();
            let got = match e {
                NoAnswer::Refused(_) => "refused",
                NoAnswer::QuotaUsedUp => "quota",
                NoAnswer::Failed(_) => "failed",
            };
            assert_eq!(got, want, "{status} {shown}");
            assert_eq!(t.join().unwrap().len(), 1, "{status}: asked once");
        }
    }

    #[test]
    fn a_stop_is_noticed_while_waiting() {
        let (base, t) = serve(vec![(503, "", String::new())]);
        let ai = Ai::at(&base, None, Some("m")).unwrap();
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            let asked = s.spawn(|| ai.ask(&question(), &stop));
            t.join().unwrap(); // answered "busy": now it waits three seconds
            let since = Instant::now();
            stop.store(true, Ordering::Relaxed);
            assert!(asked.join().unwrap().is_err());
            assert!(since.elapsed() < Duration::from_secs(2));
        });
    }

    #[test]
    fn a_program_that_is_not_running_says_so_at_once() {
        // A port that was free a moment ago.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let ai = Ai::new(
            service("ollama").unwrap(),
            Some(&format!("http://localhost:{port}/v1")),
            None,
            None,
        )
        .unwrap();
        let t = Instant::now();
        let e = ai.ask(&question(), &GO_ON).unwrap_err();
        assert!(
            e.is_final() && e.to_string().contains("is it running"),
            "{e}"
        );
        // Windows takes seconds to refuse; asking again and again would take most of a minute.
        assert!(t.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn models_are_listed_whatever_the_wrapping() {
        for (key, body, want) in [
            (
                "gemini",
                r#"{"models": [{"name": "models/b", "supportedGenerationMethods": ["generateContent"]},
                    {"name": "models/embed", "supportedGenerationMethods": ["embedContent"]}]}"#,
                vec!["b"],
            ),
            (
                "claude",
                r#"{"data": [{"id": "z"}, {"id": "a"}]}"#,
                vec!["a", "z"],
            ),
            (
                "together",
                r#"[{"id": "Org/M-1"}, {"id": "bad name"}]"#,
                vec!["Org/M-1"],
            ),
        ] {
            let (base, t) = serve(vec![(200, "", body.into())]);
            let ai = Ai::new(service(key).unwrap(), Some(&base), Some("k"), None).unwrap();
            assert_eq!(ai.models().unwrap(), want);
            assert!(t.join().unwrap()[0].starts_with("GET /v1/models"));
        }
        let (base, t) = serve(vec![(401, "", r#"{"detail": "no such key"}"#.into())]);
        let e = Ai::at(&base, None, None).unwrap().models().unwrap_err();
        assert!(e.to_string().contains("no such key"), "{e}");
        t.join().unwrap();
    }

    #[test]
    fn busy_means_later() {
        let mut h = heard(429, r#"{"error": {"details": [{"retryDelay": "37s"}]}}"#);
        let later = |s| Reply::Later(Duration::from_secs(s));
        assert_eq!(understand(Form::Gemini, &h, WAIT), later(38));
        h.retry_after = Some(9.0);
        assert_eq!(understand(Form::Chat, &h, WAIT), later(10));
        h.retry_after = Some(1e300);
        assert_eq!(understand(Form::Chat, &h, WAIT), later(121));
        assert_eq!(understand(Form::Anthropic, &heard(529, ""), WAIT), later(3));
        let day = r#"[{"error": {"message": "Quota exceeded: RequestsPerDayPerProject"}}]"#;
        assert_eq!(
            understand(Form::Gemini, &heard(429, day), WAIT),
            Reply::No(NoAnswer::QuotaUsedUp)
        );
    }

    #[test]
    fn addresses_keys_and_models_can_only_be_that() {
        for s in SERVICES {
            let here = check_address(s.base).unwrap();
            assert_eq!(here, s.key_variable.is_empty(), "{}", s.key);
            assert!(
                s.model.is_empty() || is_model_name(s.model, s.form),
                "{}",
                s.key
            );
            assert_eq!(service(&s.key.to_uppercase()), Some(s));
        }
        for bad in [
            "http://192.168.1.5:11434/v1",
            "http://example.com",
            "http://localhost.evil.example",
            "http://localhost@evil.example",
            "https://user:pw@evil.example",
            "https://a.example/v1?x=1",
            "https://a.example/../x",
            "ftp://a.example",
            "https://",
            "",
        ] {
            assert!(Ai::at(bad, None, Some("m")).is_err(), "{bad}");
        }
        assert!(Ai::at("https://ai.example.org:8443/v1/", None, Some("Org/m:1")).is_ok());
        assert!(
            !Ai::at("https://ai.example.org", None, Some("m"))
                .unwrap()
                .stays_here()
        );
        let gemini = service("gemini").unwrap();
        for bad in ["../x", "a/b", "x?y", "x:z", "-a", "a b"] {
            assert!(
                Ai::new(gemini, None, Some("k"), Some(bad)).is_err(),
                "{bad}"
            );
        }
        assert!(Ai::new(gemini, None, None, None).is_err(), "no key");
        assert!(Ai::new(gemini, None, Some("a b"), None).is_err());
        let ai = Ai::new(gemini, None, Some(" s3cret "), None).unwrap();
        assert!(!format!("{ai:?}").contains("s3cret"));
        let ollama = |m| Ai::new(service("ollama").unwrap(), None, None, m).unwrap();
        assert!(ollama(None).stays_here());
        assert!(
            !ollama(Some("qwen3-vl:235b-cloud")).stays_here(),
            "Ollama's servers"
        );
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
        let p = prompt(&question());
        assert!(p.contains("taken in Tamil Nadu, India in December"));
        assert!(p.contains("Shikra (Tachyspiza badia)"));
        assert!(!prompt(&Question::default()).contains("taken in"));
        assert_eq!(month_name(0), None);
        assert_eq!(month_name(13), None);
    }
}
