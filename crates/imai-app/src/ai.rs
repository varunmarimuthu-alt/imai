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
    /// Where its key is.
    pub keys: KeysFrom,
}

impl Second {
    /// The AI, with its key.
    ///
    /// # Errors
    /// Why not, in words for the user.
    pub fn connect(&self) -> Result<Ai, String> {
        let key = self.keys.0.get(&self.choice.key_id())?;
        let ai = self.choice.connect(key.as_deref())?;
        if ai.model().is_empty() {
            return Err(format!(
                "Choose a model for {} in Settings.",
                self.choice.name()
            ));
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
        assert!(of("ollama").connect(None).unwrap().stays_here());
        assert!(of(OWN_ADDRESS).connect(None).is_err(), "no address yet");
        let own = |address: &str| AiChoice {
            address: address.into(),
            ..of(OWN_ADDRESS)
        };
        assert!(own("https://ai.example.org/v1").connect(None).is_ok());
        assert!(own("http://ai.example.org/v1").connect(None).is_err());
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
