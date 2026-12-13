// SPDX-License-Identifier: GPL-3.0-or-later
//! The director's lines in `~/.local/state/gimbal-ai/log` (AI4 T2), the
//! file AI2's removal log already uses: one line per request (time, client
//! address, route, model, waited ms, first-token ms, total ms, status) and
//! per load or unload (engine, model, context, seconds, memory before and
//! after). **Never a message's text.** Rotated at 5 MB, one old file kept
//! (`log.1`).

use std::io::Write;
use std::path::{Path, PathBuf};

pub const ROTATE_AT: u64 = 5 * 1000 * 1000;

fn old(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".1");
    PathBuf::from(s)
}

/// Appends one line, `TIME\tevent\tKIND\tFIELDS…`, rotating first when the
/// file has reached `ROTATE_AT`.
pub fn event(path: &Path, kind: &str, fields: &[(&str, String)]) {
    event_at(path, kind, fields, ROTATE_AT);
}

pub fn event_at(path: &Path, kind: &str, fields: &[(&str, String)], rotate_at: u64) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= rotate_at) {
        let _ = std::fs::rename(path, old(path));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut line = format!("{}\tevent\t{kind}", crate::remove::utc(now));
    for (k, v) in fields {
        // One line, one field: tabs and newlines never get in.
        let v: String = v
            .chars()
            .map(|c| {
                if c == '\t' || c == '\n' || c == '\r' {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        line.push_str(&format!("\t{k}={v}"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_rotation() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai4-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("gimbal-ai/log");
        for i in 0..30 {
            event_at(
                &p,
                "request",
                &[
                    ("model", format!("m{i}")),
                    ("route", "/v1/chat\tcompletions".into()),
                ],
                400,
            );
        }
        let now = std::fs::read_to_string(&p).unwrap();
        let before = std::fs::read_to_string(old(&p)).unwrap();
        assert!(now.len() < 500 && !before.is_empty());
        let line = now.lines().last().unwrap();
        assert!(
            line.contains("\tevent\trequest\tmodel=m29\troute=/v1/chat completions"),
            "{line}"
        );
        assert!(!dir.join("gimbal-ai/log.1.1").exists(), "one old file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
