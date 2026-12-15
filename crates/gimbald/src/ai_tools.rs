// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8's local-pages switch (decision 6): `/etc/gimbal/ai-tools.json`,
//! written only here, as root, after polkit's `auth_admin` (the password is
//! asked every time, never kept). The director only reads it; nothing in
//! the person's home folder can turn the check off.

use std::os::unix::fs::PermissionsExt;

use crate::service::Job;

#[derive(Debug, Clone, Default)]
struct AiToolsFile {
    local_pages: bool,
    unsandboxed: Vec<(String, String)>,
}

fn read_file(path: &std::path::Path) -> AiToolsFile {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AiToolsFile::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return AiToolsFile::default();
    };
    let local_pages = v
        .get("local_pages")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let unsandboxed = v
        .get("unsandboxed")
        .and_then(|u| u.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    Some((
                        e.get("id")?.as_str()?.to_string(),
                        e.get("pin")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    AiToolsFile {
        local_pages,
        unsandboxed,
    }
}

fn format_file(f: &AiToolsFile) -> String {
    if f.unsandboxed.is_empty() {
        return format!(
            "{{\"local_pages\": {}}}\n",
            if f.local_pages { "true" } else { "false" }
        );
    }
    let entries: Vec<String> = f
        .unsandboxed
        .iter()
        .map(|(id, pin)| {
            format!(
                "{{\"id\": {}, \"pin\": {}}}",
                serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into()),
                serde_json::to_string(pin).unwrap_or_else(|_| "\"\"".into())
            )
        })
        .collect();
    format!(
        "{{\"local_pages\": {}, \"unsandboxed\": [{}]}}\n",
        if f.local_pages { "true" } else { "false" },
        entries.join(", ")
    )
}

fn write_struct(path: &std::path::Path, f: &AiToolsFile) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format_file(f))
        .map_err(|e| format!("couldn't write ai-tools.json: {e}"))?;
    // The file is root's because gimbald is root; 0644 so the director can
    // read it, but only root can write it.
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("couldn't write ai-tools.json: {e}"))
}

fn write_file(path: &std::path::Path, on: bool) -> Result<(), String> {
    let mut f = read_file(path);
    f.local_pages = on;
    write_struct(path, &f)
}

fn apply_unsandboxed(f: &mut AiToolsFile, id: &str, pin: &str, on: bool) {
    f.unsandboxed.retain(|(i, _)| i != id);
    if on {
        f.unsandboxed.push((id.to_string(), pin.to_string()));
    }
}

/// `SetAiUnsandboxed(s id, s pin, b on)`: on adds or replaces the id's pin
/// in the root-owned `unsandboxed` list; off removes every entry for the
/// id (AI8b r1, F1), keeping `local_pages` as it is.
pub async fn set_unsandboxed(
    job: &mut Job,
    id: &str,
    pin: &str,
    on: bool,
) -> Result<String, String> {
    let path = job.config().ai_tools_file.clone();
    job.progress(0.2, "Saving the AI tool's sandbox setting");
    let mut f = read_file(&path);
    apply_unsandboxed(&mut f, id, pin, on);
    write_struct(&path, &f)?;
    job.log(&format!(
        "ai-tools.json: unsandboxed {} {} (root-owned, 0644)",
        id,
        if on { "added" } else { "removed" }
    ));
    Ok(if on {
        format!("{id} may now run without the sandbox.")
    } else {
        format!("{id} runs in the sandbox again.")
    })
}

/// `SetAiLocalPages(b on)`: writes the root-owned switch. No rebuild: the
/// director re-reads the file when it changes.
pub async fn set(job: &mut Job, on: bool) -> Result<String, String> {
    let path = job.config().ai_tools_file.clone();
    job.progress(0.2, "Saving the AI tools setting");
    write_file(&path, on)?;
    job.log(&format!(
        "ai-tools.json: local_pages = {on} (root-owned, 0644)"
    ));
    Ok(if on {
        "AI tools may open pages on this computer and your home network.".into()
    } else {
        "AI tools can't open pages on this computer or your home network.".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_0644_and_only_the_root_owned_file_says_on() {
        let dir = std::env::temp_dir().join(format!("gimbald-ai8-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("ai-tools.json");
        write_file(&p, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "{\"local_pages\": true}\n"
        );
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o644
        );
        write_file(&p, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "{\"local_pages\": false}\n"
        );
        let policy = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/gimbald/io.github.kcanady21.gimbal.policy"),
        )
        .unwrap();
        let action = policy
            .split("ai-local-pages")
            .nth(1)
            .and_then(|s| s.split("</action>").next())
            .unwrap();
        assert!(action.contains("<allow_active>auth_admin</allow_active>"));
        assert!(!action.contains("auth_admin_keep"));
        // AI8b: the unsandboxed list keeps local_pages and the file stays 0644.
        write_file(&p, true).unwrap();
        let f = AiToolsFile {
            local_pages: true,
            unsandboxed: vec![("time".into(), "1.0:abc".into())],
        };
        write_struct(&p, &f).unwrap();
        let back = read_file(&p);
        assert!(back.local_pages);
        assert_eq!(back.unsandboxed, [("time".into(), "1.0:abc".into())]);
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .contains("\"local_pages\": true")
        );
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o644
        );
        let action2 = policy
            .split("ai-unsandboxed-tool")
            .nth(1)
            .and_then(|s| s.split("</action>").next())
            .unwrap();
        for allow in ["allow_any", "allow_inactive", "allow_active"] {
            assert!(
                action2.contains(&format!("<{allow}>auth_admin</{allow}>")),
                "{allow}"
            );
        }
        assert!(!action2.contains("auth_admin_keep"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn turning_unsandboxed_off_removes_every_entry_for_the_id() {
        let mut f = AiToolsFile {
            local_pages: false,
            unsandboxed: vec![
                ("time".into(), "1.0:aaa".into()),
                ("time".into(), "2.0:bbb".into()),
                ("other".into(), "1.0:ccc".into()),
            ],
        };
        apply_unsandboxed(&mut f, "time", "2.0:bbb", false);
        assert_eq!(f.unsandboxed, [("other".into(), "1.0:ccc".into())]);
        // on still replaces the id's entries.
        apply_unsandboxed(&mut f, "other", "2.0:ddd", true);
        assert_eq!(f.unsandboxed, [("other".into(), "2.0:ddd".into())]);
    }
}
