// SPDX-License-Identifier: GPL-3.0-or-later
//! The director doesn't read or rewrite what's being said (AI4 decision
//! 2): for a `POST /v1/*` with a JSON body it reads `model` and `stream`,
//! and swaps the model's name for the engine's own. Everything else is
//! passed on byte for byte: only the bytes of the `model` value change (or
//! `"model": NAME,` is put first, when the body has none).

use serde_json::value::RawValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    /// The `model` asked for (None: none, or not a string).
    pub model: Option<String>,
    pub stream: bool,
    /// Where the model's value is in the body (with its quotes).
    span: Option<(usize, usize)>,
    /// Where the object's `{` is.
    open: usize,
}

/// Reads a request body. Err: not a JSON object.
pub fn read(body: &[u8]) -> Result<Read, String> {
    let text =
        std::str::from_utf8(body).map_err(|_| "The request isn't UTF-8 text.".to_string())?;
    let map: std::collections::BTreeMap<String, &RawValue> = serde_json::from_str(text)
        .map_err(|e| format!("The request isn't a JSON object ({e})."))?;
    let start = text.as_ptr() as usize;
    let mut out = Read {
        model: None,
        stream: false,
        span: None,
        open: text.find('{').unwrap_or(0),
    };
    if let Some(raw) = map.get("model") {
        let at = raw.get().as_ptr() as usize - start;
        out.span = Some((at, at + raw.get().len()));
        out.model = serde_json::from_str::<String>(raw.get()).ok();
    }
    if let Some(raw) = map.get("stream") {
        out.stream = raw.get().trim() == "true";
    }
    Ok(out)
}

/// The body with `name` as its model.
pub fn with_model(body: &[u8], r: &Read, name: &str) -> Vec<u8> {
    let quoted = serde_json::to_string(name).expect("a string");
    let mut out = Vec::with_capacity(body.len() + quoted.len() + 12);
    match r.span {
        Some((a, b)) => {
            out.extend_from_slice(&body[..a]);
            out.extend_from_slice(quoted.as_bytes());
            out.extend_from_slice(&body[b..]);
        }
        None => {
            let open = r.open + 1;
            out.extend_from_slice(&body[..open]);
            out.extend_from_slice(b"\"model\":");
            out.extend_from_slice(quoted.as_bytes());
            // An empty object takes no comma.
            let rest = &body[open..];
            if rest.iter().any(|c| !c.is_ascii_whitespace() && *c != b'}') {
                out.push(b',');
            }
            out.extend_from_slice(rest);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_models_bytes_change() {
        let body = br#"{ "messages": [{"role":"user","content":"model: \"x\""}],
  "model" : "qwen4-35b-a3b-q4", "stream":true, "temperature": 0.70 }"#;
        let r = read(body).unwrap();
        assert_eq!(r.model.as_deref(), Some("qwen4-35b-a3b-q4"));
        assert!(r.stream);
        let out = with_model(body, &r, "maya-qwen4-fitq-4.0bpw");
        let want = String::from_utf8_lossy(body)
            .replace(r#""qwen4-35b-a3b-q4""#, r#""maya-qwen4-fitq-4.0bpw""#);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            want,
            "the rest byte for byte"
        );
    }

    #[test]
    fn no_model_puts_one_first_and_bad_bodies_are_errors() {
        let body = br#"{"messages":[]}"#;
        let r = read(body).unwrap();
        assert_eq!(r.model, None);
        assert!(!r.stream);
        assert_eq!(
            with_model(body, &r, "a"),
            br#"{"model":"a","messages":[]}"#.to_vec()
        );
        let r = read(b" {} ").unwrap();
        assert_eq!(with_model(b" {} ", &r, "a"), br#" {"model":"a"} "#.to_vec());
        assert!(read(b"[1]").is_err());
        assert!(read(b"nope").is_err());
        // A model that isn't a string is replaced all the same.
        let r = read(br#"{"model": 5}"#).unwrap();
        assert_eq!(r.model, None);
        assert_eq!(
            with_model(br#"{"model": 5}"#, &r, "a"),
            br#"{"model": "a"}"#.to_vec()
        );
    }
}
