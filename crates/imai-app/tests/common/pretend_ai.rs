// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A pretend AI on this computer that speaks the `chat/completions` form, and remembers every
//! request.

#![allow(dead_code, clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

pub(crate) struct PretendAi {
    /// Its address, for the settings.
    pub(crate) address: String,
    /// Every request: the head and the body.
    pub(crate) asked: Arc<Mutex<Vec<String>>>,
}

/// Answers `species` with 95 % to every picture; with another key than `key`, refuses.
pub(crate) fn start(species: &'static str, key: &'static str) -> PretendAi {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&asked);
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let mut r = BufReader::new(s);
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                head += &line;
            }
            let mut body = vec![0; length];
            r.read_exact(&mut body).unwrap();
            let allowed = head.contains(&format!("Bearer {key}"));
            let models = head.starts_with("GET");
            log.lock()
                .unwrap()
                .push(head + "\n" + &String::from_utf8(body).unwrap());
            let (status, reply) = if !allowed {
                (401, r#"{"error": {"message": "wrong key"}}"#.to_owned())
            } else if models {
                (200, r#"{"data": [{"id": "sees-well"}]}"#.to_owned())
            } else {
                let answer = serde_json::json!({
                    "kind": "bird", "order": "", "common_name": species,
                    "scientific_name": "", "confidence": 0.95, "alternatives": []
                });
                let reply = serde_json::json!({
                    "choices": [{"message": {"content": answer.to_string()}}]
                });
                (200, reply.to_string())
            };
            let _ = write!(
                r.get_mut(),
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    PretendAi { address, asked }
}
