// SPDX-License-Identifier: GPL-3.0-or-later
//! A blocking client of the director's control socket (AI4 T6), on std's
//! `UnixStream`: Gimbal Manager calls it on `gio::spawn_blocking`, and the
//! `gimbal-ai` command uses it. One request at a time per connection;
//! [`Client::events`] turns a connection into a stream of events.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::protocol::{Request, Response};

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next: u64,
}

/// A failed call: the director's words, and its code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub message: String,
    pub code: Option<String>,
    /// The answer's `result`, when a failure carries data (`memory`).
    pub data: Option<serde_json::Value>,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn io(e: std::io::Error) -> Failed {
    Failed {
        message: format!("Local AI isn't answering ({e})."),
        code: Some("connect".into()),
        data: None,
    }
}

impl Client {
    /// Connects to the socket. `timeout` bounds each read (a load may take
    /// up to 20 minutes: pass None for those).
    pub fn connect(socket: &Path, timeout: Option<Duration>) -> Result<Client, Failed> {
        let s = UnixStream::connect(socket).map_err(io)?;
        s.set_read_timeout(timeout).map_err(io)?;
        s.set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(io)?;
        Ok(Client {
            reader: BufReader::new(s.try_clone().map_err(io)?),
            writer: s,
            next: 1,
        })
    }

    /// One call: the raw result.
    pub fn call_value(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, Failed> {
        let id = self.next;
        self.next += 1;
        let req = Request {
            v: 1,
            id,
            method: method.into(),
            params,
        };
        let mut line = serde_json::to_string(&req).expect("plain data");
        line.push('\n');
        self.writer.write_all(line.as_bytes()).map_err(io)?;
        loop {
            let mut text = String::new();
            if self.reader.read_line(&mut text).map_err(io)? == 0 {
                return Err(Failed {
                    message: "Local AI closed the connection.".into(),
                    code: Some("connect".into()),
                    data: None,
                });
            }
            let Ok(r) = serde_json::from_str::<Response>(&text) else {
                continue;
            };
            if r.id != id {
                continue;
            }
            return if r.ok {
                Ok(r.result.unwrap_or(serde_json::Value::Null))
            } else {
                Err(Failed {
                    message: r.error.unwrap_or_else(|| "It failed.".into()),
                    code: r.code,
                    data: r.result,
                })
            };
        }
    }

    /// One call, its result read as `T`.
    pub fn call<T: DeserializeOwned>(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<T, Failed> {
        let v = self.call_value(method, params)?;
        serde_json::from_value(v).map_err(|e| Failed {
            message: format!("Local AI answered something unexpected ({e})."),
            code: Some("bad".into()),
            data: None,
        })
    }

    /// Subscribes to events: `each` gets every event until it returns false
    /// or the connection ends.
    pub fn events(mut self, mut each: impl FnMut(serde_json::Value) -> bool) -> Result<(), Failed> {
        self.writer.set_read_timeout(None).map_err(io)?;
        self.call_value("events", serde_json::json!({}))?;
        loop {
            let mut text = String::new();
            if self.reader.read_line(&mut text).map_err(io)? == 0 {
                return Ok(());
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
                && v.get("event").is_some()
                && !each(v)
            {
                return Ok(());
            }
        }
    }
}
