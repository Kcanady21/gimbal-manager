// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8's local-pages switch (decision 6): `/etc/gimbal/ai-tools.json`,
//! written only here, as root, after polkit's `auth_admin` (the password is
//! asked every time, never kept). The director only reads it; nothing in
//! the person's home folder can turn the check off.

use std::os::unix::fs::PermissionsExt;

use crate::service::Job;

fn write_file(path: &std::path::Path, on: bool) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    }
    let text = format!(
        "{{\"local_pages\": {}}}\n",
        if on { "true" } else { "false" }
    );
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write ai-tools.json: {e}"))?;
    // The file is root's because gimbald is root; 0644 so the director can
    // read it, but only root can write it.
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("couldn't write ai-tools.json: {e}"))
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
        let _ = std::fs::remove_dir_all(&dir);
    }
}
