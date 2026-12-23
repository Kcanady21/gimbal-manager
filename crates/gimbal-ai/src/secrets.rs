// SPDX-License-Identifier: GPL-3.0-or-later
//! AI-D23's fixed list of secrets: paths that a sandboxed tool never sees,
//! even inside a folder the person granted. AI8b covers each of these inside
//! the tool's sandbox; AI8d's file tools use the same list.

use std::path::{Path, PathBuf};

/// One thing that stays hidden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretPath {
    /// The path relative to the person's home folder.
    pub relative: &'static str,
    /// A single file (an empty file covers it) rather than a folder.
    pub file: bool,
}

/// Every path hidden from sandboxed tools, relative to the home folder.
pub const PATHS: &[SecretPath] = &[
    SecretPath {
        relative: ".ssh",
        file: false,
    },
    SecretPath {
        relative: ".gnupg",
        file: false,
    },
    SecretPath {
        relative: ".local/share/keyrings",
        file: false,
    },
    // Browser profiles.
    SecretPath {
        relative: ".mozilla",
        file: false,
    },
    SecretPath {
        relative: ".config/google-chrome",
        file: false,
    },
    SecretPath {
        relative: ".config/chromium",
        file: false,
    },
    SecretPath {
        relative: ".config/BraveSoftware",
        file: false,
    },
    SecretPath {
        relative: ".config/brave",
        file: false,
    },
    SecretPath {
        relative: ".librewolf",
        file: false,
    },
    SecretPath {
        relative: ".zen",
        file: false,
    },
    SecretPath {
        relative: ".var/app/org.mozilla.firefox",
        file: false,
    },
    SecretPath {
        relative: ".var/app/com.google.Chrome",
        file: false,
    },
    SecretPath {
        relative: ".var/app/org.chromium.Chromium",
        file: false,
    },
    // Other programs' settings and data.
    SecretPath {
        relative: ".config/gh",
        file: false,
    },
    SecretPath {
        relative: ".claude",
        file: false,
    },
    SecretPath {
        relative: ".claude.json",
        file: true,
    },
    SecretPath {
        relative: ".config/opencode",
        file: false,
    },
    SecretPath {
        relative: ".local/share/opencode",
        file: false,
    },
    SecretPath {
        relative: ".local/state/opencode",
        file: false,
    },
    SecretPath {
        relative: ".cache/opencode",
        file: false,
    },
    SecretPath {
        relative: ".hermes",
        file: false,
    },
    SecretPath {
        relative: ".local/share/hermes",
        file: false,
    },
    // Gimbal's own AI data: the tool's own folder is bound after these covers.
    SecretPath {
        relative: ".config/gimbal-ai",
        file: false,
    },
    SecretPath {
        relative: ".local/share/gimbal-ai",
        file: false,
    },
    // The key that signs Gimbal OS's packages, where its developer has it.
    SecretPath {
        relative: ".local/share/gimbal-cache",
        file: false,
    },
];

/// The absolute paths in `home` that stay hidden.
pub fn paths(home: &Path) -> Vec<(PathBuf, bool)> {
    PATHS
        .iter()
        .map(|s| (home.join(s.relative), s.file))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secrets_list_names_the_dangerous_folders() {
        let home = Path::new("/home/person");
        let all = paths(home);
        for wanted in [
            "/home/person/.ssh",
            "/home/person/.gnupg",
            "/home/person/.local/share/keyrings",
            "/home/person/.config/gh",
            "/home/person/.claude",
            "/home/person/.claude.json",
            "/home/person/.config/opencode",
            "/home/person/.hermes",
            "/home/person/.config/gimbal-ai",
            "/home/person/.local/share/gimbal-ai",
            "/home/person/.local/share/gimbal-cache",
        ] {
            assert!(
                all.iter().any(|(p, _)| p == Path::new(wanted)),
                "missing {wanted}"
            );
        }
        assert!(
            all.iter()
                .any(|(p, file)| p.ends_with(".claude.json") && *file)
        );
    }
}
