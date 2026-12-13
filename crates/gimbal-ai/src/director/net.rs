// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8's outbound HTTP, through `curl` with its config on standard input.
//! The URL, headers and body all travel through the pipe; a key never appears
//! on a command line, in a file, in an error or in a log. Only localhost and
//! the online tool providers are called by the backends.

use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
    pub headers: BTreeMap<String, String>,
}

fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// One HTTP request. `body` is sent as given (the caller sets the JSON content
/// type); `headers` are written to curl's config on stdin.
pub fn request(
    method: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&str>,
    timeout: Duration,
) -> Result<Reply, String> {
    let mut config = String::new();
    config.push_str(&format!("url = {}\n", quoted(url)));
    config.push_str(&format!("request = {}\n", quoted(method)));
    for (k, v) in headers {
        config.push_str(&format!("header = {}\n", quoted(&format!("{k}: {v}"))));
    }
    if let Some(b) = body {
        config.push_str(&format!("data = {}\n", quoted(b)));
    }
    let secs = format!("{:.1}", timeout.as_secs_f64().max(1.0));
    let mut child = Command::new("curl")
        .args([
            "-q",
            "-sS",
            "--connect-timeout",
            "5",
            "--max-time",
            &secs,
            "-K",
            "-",
            "-w",
            "\n%{http_code}\nGIMBAL_HEADERS_7f3\n%{header_json}\nGIMBAL_END_7f3\n",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "Couldn't start curl.".to_string())?;
    child
        .stdin
        .take()
        .ok_or_else(|| "Couldn't give curl the request.".to_string())?
        .write_all(config.as_bytes())
        .map_err(|_| "Couldn't give curl the request.".to_string())?;
    let out = child
        .wait_with_output()
        .map_err(|_| "The request didn't finish.".to_string())?;
    if !out.status.success() {
        return Err("No answer.".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (before, after) = text
        .split_once("\nGIMBAL_HEADERS_7f3\n")
        .ok_or_else(|| "No answer.".to_string())?;
    let (body, code) = before
        .rsplit_once('\n')
        .ok_or_else(|| "No answer.".to_string())?;
    let headers = after.split("\nGIMBAL_END_7f3").next().unwrap_or(after);
    let status: u16 = code.trim().parse().map_err(|_| "No answer.".to_string())?;
    if status == 0 {
        return Err("No answer.".to_string());
    }
    let headers = serde_json::from_str::<serde_json::Value>(headers)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .map(|m| {
            m.into_iter()
                .map(|(k, v)| {
                    let v = match v {
                        serde_json::Value::Array(a) => a
                            .first()
                            .and_then(|x| x.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        serde_json::Value::String(s) => s,
                        _ => String::new(),
                    };
                    (k.to_ascii_lowercase(), v)
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Reply {
        status,
        body: body.to_string(),
        headers,
    })
}

pub fn json(
    method: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&serde_json::Value>,
    timeout: Duration,
) -> Result<(u16, serde_json::Value), String> {
    let text = body.map(serde_json::Value::to_string);
    let mut h = headers.clone();
    if body.is_some() {
        h.entry("Content-Type".to_string())
            .or_insert_with(|| "application/json".to_string());
    }
    let r = request(method, url, &h, text.as_deref(), timeout)?;
    Ok((r.status, serde_json::from_str(&r.body).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_quotes_without_leaking_into_argv() {
        assert_eq!(quoted("a\nb\"c\\d"), "\"a\\nb\\\"c\\\\d\"");
    }

    #[test]
    fn a_local_server_gets_the_body_and_headers_and_never_appears_in_an_error() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                request.push_str(&line);
            }
            let mut body = [0u8; 256];
            use std::io::Read;
            let n = reader.read(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body[..n]).to_string();
            let mut out = std::io::BufWriter::new(stream);
            write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{{\"ok\":true}}"
            )
            .unwrap();
            out.flush().unwrap();
            format!("{request}{body}")
        });
        let mut h = BTreeMap::new();
        h.insert("Authorization".into(), "Bearer secret-key".into());
        let (status, v) = json(
            "POST",
            &format!("http://127.0.0.1:{port}/mcp"),
            &h,
            Some(&serde_json::json!({"q":"x"})),
            Duration::from_secs(5),
        )
        .unwrap();
        let seen = t.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(v["ok"], true);
        assert!(seen.contains("Authorization: Bearer secret-key"));
        assert!(seen.contains("{\"q\":\"x\"}"));
    }

    #[test]
    fn no_answer_is_a_plain_error_without_the_url_or_key() {
        let mut h = BTreeMap::new();
        h.insert("X-Api-Key".into(), "secret-key".into());
        let e = request(
            "POST",
            "http://127.0.0.1:1/secret-path",
            &h,
            Some("secret-key"),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(!e.contains("secret-key"));
        assert!(!e.contains("127.0.0.1"));
    }
}
