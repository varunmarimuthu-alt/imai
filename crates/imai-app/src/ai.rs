// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The second opinion as the app offers it: which AI, and the user's own key.
//!
//! Off until the user turns it on. The key is kept by the system's own password store (Windows
//! Credential Manager; the Secret Service, that is GNOME Keyring or `KWallet`, on Linux), never
//! in Imai's settings, its log or an error message. Without such a store the key lasts until
//! Imai closes. The store may ask the user something, so it is only used on worker threads.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use imai_id::ai::{Ai, SERVICES, Service, service};
use imai_id::second::InTurn;
use serde::{Deserialize, Serialize};

/// The choice that means "at an address of my own".
pub const OWN_ADDRESS: &str = "own";

/// Which AI is asked, kept in the settings. Never the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiChoice {
    /// Ask about the photos the offline engine is unsure of.
    pub on: bool,
    /// One of [`SERVICES`] by its key, or [`OWN_ADDRESS`].
    pub service: String,
    /// The model; empty for the service's usual one.
    pub model: String,
    /// The address for [`OWN_ADDRESS`].
    pub address: String,
}

impl Default for AiChoice {
    fn default() -> Self {
        Self {
            on: false,
            service: "claude".into(),
            model: String::new(),
            address: String::new(),
        }
    }
}

impl AiChoice {
    /// A choice saved by an earlier Imai of a service no longer offered: off, and back to the
    /// usual one. Never another service in its place without the user.
    pub fn mend(&mut self) {
        if self.service != OWN_ADDRESS && service(&self.service).is_none() {
            *self = Self::default();
        }
    }

    /// The known service chosen; `None` for an address of the user's own.
    pub fn known(&self) -> Option<&'static Service> {
        (self.service != OWN_ADDRESS).then(|| service(&self.service).unwrap_or(&SERVICES[0]))
    }

    /// Its name for the user.
    pub fn name(&self) -> &'static str {
        self.known().map_or("Your own AI", |s| s.name)
    }

    /// What its key is kept under. A key typed for one address is never sent to another.
    pub fn key_id(&self) -> String {
        match self.known() {
            Some(s) => s.key.to_owned(),
            None => format!("{OWN_ADDRESS} {}", self.address.trim()),
        }
    }

    /// It cannot be used without a key.
    pub fn needs_key(&self) -> bool {
        self.known().is_some_and(|s| !s.key_variable.is_empty())
    }

    /// The model asked, or empty when the user has to choose one.
    pub fn model_used(&self) -> &str {
        match self.known() {
            Some(s) if self.model.is_empty() => s.model,
            _ => &self.model,
        }
    }

    /// Whether nothing leaves this computer, for the words in Settings. Cheap enough for every
    /// frame; the same answer as [`Ai::stays_here`].
    pub fn stays_here(&self) -> bool {
        let base = self.known().map_or(self.address.trim(), |s| s.base);
        let rest = base
            .strip_prefix("http://")
            .or_else(|| base.strip_prefix("https://"))
            .unwrap_or_default();
        let here = ["localhost", "127.0.0.1", "[::1]"].iter().any(|h| {
            rest.strip_prefix(h)
                .is_some_and(|r| r.is_empty() || r.starts_with([':', '/']))
        });
        here && !self.model_used().ends_with("cloud")
    }

    /// The AI, ready to ask.
    ///
    /// # Errors
    /// Why not, in words for the user; never the key.
    pub fn connect(&self, key: Option<&str>) -> Result<Ai, String> {
        if self.needs_key() && key.is_none_or(|k| k.trim().is_empty()) {
            return Err(format!("{} needs your own key.", self.name()));
        }
        let model = Some(self.model.trim()).filter(|m| !m.is_empty());
        match self.known() {
            Some(s) => Ai::new(s, None, key, model),
            None if self.address.trim().is_empty() => {
                return Err("Type the address of your AI.".into());
            }
            None => Ai::at(&self.address, key, model),
        }
        .map_err(|e| e.to_string())
    }
}

/// Where keys are kept, by service.
pub trait Keys: Send + Sync {
    /// The key, if there is one.
    ///
    /// # Errors
    /// Why the store could not be read, in words for the user.
    fn get(&self, service: &str) -> Result<Option<String>, String>;

    /// Keeps a key, or with `None` forgets it. Returns whether it outlives this run of Imai.
    ///
    /// # Errors
    /// Why not, in words for the user.
    fn set(&self, service: &str, key: Option<&str>) -> Result<bool, String>;
}

/// The keys store to use, as an option of the app.
#[derive(Clone)]
pub struct KeysFrom(pub Arc<dyn Keys>);

impl Default for KeysFrom {
    fn default() -> Self {
        Self(Arc::new(SystemKeys::default()))
    }
}

impl std::fmt::Debug for KeysFrom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeysFrom")
    }
}

/// Keys kept until Imai closes, for systems without a password store (and tests).
#[derive(Default)]
pub struct SessionKeys(Mutex<BTreeMap<String, String>>);

impl Keys for SessionKeys {
    fn get(&self, service: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().ok().and_then(|m| m.get(service).cloned()))
    }

    fn set(&self, service: &str, key: Option<&str>) -> Result<bool, String> {
        if let Ok(mut m) = self.0.lock() {
            match key {
                Some(k) => m.insert(service.to_owned(), k.to_owned()),
                None => m.remove(service),
            };
        }
        Ok(false)
    }
}

/// The system's password store, with [`SessionKeys`] where there is none.
#[derive(Default)]
pub struct SystemKeys {
    until_closed: SessionKeys,
}

#[cfg(any(windows, target_os = "linux"))]
fn entry(service: &str) -> Result<keyring_core::Entry, keyring_core::Error> {
    #[cfg(windows)]
    let store = windows_native_keyring_store::Store::new()?;
    #[cfg(target_os = "linux")]
    let store = zbus_secret_service_keyring_store::Store::new()?;
    let store: Arc<keyring_core::CredentialStore> = store;
    keyring_core::Entry::new_in_store(&store, "Imai", &format!("ai-key-{service}"))
}

#[cfg(any(windows, target_os = "linux"))]
fn failed(op: &'static str, e: &keyring_core::Error) {
    // The kind only: some errors carry the stored bytes.
    let kind = match e {
        keyring_core::Error::NoStorageAccess(_) => "no access",
        keyring_core::Error::PlatformFailure(_) => "platform failure",
        _ => "other",
    };
    tracing::warn!(op, kind, "the system's password store could not be used");
}

impl Keys for SystemKeys {
    fn get(&self, service: &str) -> Result<Option<String>, String> {
        #[cfg(any(windows, target_os = "linux"))]
        match entry(service).and_then(|e| e.get_password()) {
            Ok(k) => return Ok(Some(k)),
            Err(keyring_core::Error::NoEntry) => {}
            Err(e) => failed("key_read", &e),
        }
        self.until_closed.get(service)
    }

    fn set(&self, service: &str, key: Option<&str>) -> Result<bool, String> {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let done = entry(service).and_then(|e| match key {
                Some(k) => e.set_password(k),
                None => match e.delete_credential() {
                    Err(keyring_core::Error::NoEntry) => Ok(()),
                    other => other,
                },
            });
            match done {
                Ok(()) => {
                    // No older one left behind it.
                    self.until_closed.set(service, None)?;
                    return Ok(true);
                }
                Err(e) => failed("key_write", &e),
            }
            if key.is_none() && self.until_closed.get(service)?.is_none() {
                return Err(
                    "The key could not be removed from the system's password store.".into(),
                );
            }
        }
        self.until_closed.set(service, key)
    }
}

/// What a naming run needs to ask for a second opinion. The key is read when the run starts.
#[derive(Clone)]
pub struct Second {
    /// Which AI.
    pub choice: AiChoice,
    /// The one asked when that one gives no answer, if the user chose one.
    pub backup: Option<AiChoice>,
    /// Where its key is.
    pub keys: KeysFrom,
}

impl Second {
    /// The AI, with its key.
    ///
    /// # Errors
    /// Why not, in words for the user.
    pub fn connect(&self) -> Result<InTurn<Ai>, String> {
        let first = self.one(&self.choice);
        let Some(backup) = &self.backup else {
            return first.map(|ai| InTurn::new(ai, None));
        };
        match (first, self.one(backup)) {
            (Ok(a), Ok(b)) => Ok(InTurn::new(a, Some(b))),
            (Ok(ai), Err(why)) | (Err(why), Ok(ai)) => {
                tracing::warn!(op = "second_opinion", %why, "only one of the two AIs can be asked");
                Ok(InTurn::new(ai, None))
            }
            (Err(a), Err(_)) => Err(a),
        }
    }

    fn one(&self, choice: &AiChoice) -> Result<Ai, String> {
        let key = self.keys.0.get(&choice.key_id())?;
        let ai = choice.connect(key.as_deref())?;
        if ai.model().is_empty() {
            return Err(format!("Choose a model for {} in Settings.", choice.name()));
        }
        Ok(ai)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn it_is_off_at_first_and_the_settings_never_hold_a_key() {
        let c = AiChoice::default();
        assert!(!c.on);
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(
            json,
            r#"{"on":false,"service":"claude","model":"","address":""}"#
        );
    }

    #[test]
    fn a_service_no_longer_offered_turns_the_asking_off() {
        let old = r#"{"ai": {"on": true, "service": "ollama", "model": "qwen3-vl:4b-instruct"}}"#;
        let s = crate::settings::Settings::from_json(old.as_bytes());
        assert_eq!(
            s.ai,
            AiChoice::default(),
            "nothing is sent anywhere instead"
        );
        let kept = r#"{"ai": {"on": true, "service": "gemini"}}"#;
        assert!(crate::settings::Settings::from_json(kept.as_bytes()).ai.on);
    }

    #[test]
    fn a_key_is_asked_for_only_where_one_is_needed() {
        let of = |s: &str| AiChoice {
            service: s.into(),
            ..AiChoice::default()
        };
        for s in SERVICES {
            let c = of(s.key);
            assert_eq!(c.connect(None).is_err(), c.needs_key(), "{}", s.key);
            assert!(c.connect(Some("k")).is_ok(), "{}", s.key);
        }
        assert!(of(OWN_ADDRESS).connect(None).is_err(), "no address yet");
        let own = |address: &str| AiChoice {
            address: address.into(),
            ..of(OWN_ADDRESS)
        };
        assert!(own("https://ai.example.org/v1").connect(None).is_ok());
        assert!(own("http://ai.example.org/v1").connect(None).is_err());
    }

    #[test]
    fn what_settings_says_about_leaving_the_computer_is_true() {
        let of = |service: &str, address: &str, model: &str| AiChoice {
            service: service.into(),
            address: address.into(),
            model: model.into(),
            ..AiChoice::default()
        };
        let mut all: Vec<AiChoice> = SERVICES.iter().map(|s| of(s.key, "", "")).collect();
        all.push(of(OWN_ADDRESS, "http://localhost:1/v1", "m-cloud"));
        for a in [
            "http://localhost:1/v1",
            "https://127.0.0.1/v1",
            "http://[::1]:8080",
            "https://localhost.example.org/v1",
            "https://ai.example.org/v1",
        ] {
            all.push(of(OWN_ADDRESS, a, "m"));
        }
        for c in all {
            let ai = c.connect(Some("k")).unwrap();
            assert_eq!(c.stays_here(), ai.stays_here(), "{c:?}");
        }
        assert!(!of(OWN_ADDRESS, "", "").stays_here());
    }

    /// The real password store, where there is one to try: Windows in CI, or a Linux session
    /// with GNOME Keyring or `KWallet`. Leaves nothing behind.
    #[test]
    fn the_systems_own_store_keeps_and_forgets_a_key() {
        let wanted = std::env::var_os("IMAI_TEST_KEYSTORE").is_some()
            || (cfg!(windows) && std::env::var_os("CI").is_some());
        if !wanted {
            return;
        }
        let id = format!("test {}", std::process::id());
        let keys = SystemKeys::default();
        assert_eq!(keys.get(&id).unwrap(), None);
        assert!(keys.set(&id, Some("sk-one")).unwrap(), "kept by the system");
        keys.set(&id, Some("sk-two")).unwrap();
        // Another run of Imai: nothing in memory.
        assert_eq!(
            SystemKeys::default().get(&id).unwrap().as_deref(),
            Some("sk-two")
        );
        assert!(keys.set(&id, None).unwrap());
        assert_eq!(SystemKeys::default().get(&id).unwrap(), None);
        assert!(keys.set(&id, None).unwrap(), "removing nothing is fine");
    }

    #[test]
    fn an_error_never_shows_the_key() {
        let c = AiChoice::default();
        let e = c.connect(Some("secret key with spaces")).unwrap_err();
        assert!(!e.contains("secret"), "{e}");
    }

    #[test]
    fn a_run_uses_the_key_of_the_ai_chosen() {
        let keys = KeysFrom(Arc::new(SessionKeys::default()));
        keys.0.set("claude", Some("one")).unwrap();
        let mut s = Second {
            backup: None,
            choice: AiChoice::default(),
            keys,
        };
        assert!(s.connect().is_ok());
        s.choice.service = "gemini".into();
        assert!(s.connect().unwrap_err().contains("needs your own key"));
        s.choice.service = "claude".into();
        s.keys.0.set("claude", None).unwrap();
        assert!(s.connect().is_err());

        let own = |address: &str| AiChoice {
            service: OWN_ADDRESS.into(),
            address: address.into(),
            ..AiChoice::default()
        };
        assert_ne!(own("https://a/v1").key_id(), own("https://b/v1").key_id());
    }
}
