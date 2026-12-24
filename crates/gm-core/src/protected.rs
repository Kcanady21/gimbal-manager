// SPDX-License-Identifier: GPL-3.0-or-later
//! The places in a home folder that malware is after: keys, saved
//! passwords, browser logins, chat and cloud sign-ins, wallets (M50 C2's
//! "looks in `~/.ssh`…" check; M51's hide list will use the same list).
//! Each has a plain name for the review ("your SSH keys").

/// One protected place, relative to the home folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// The path under the home folder, without `~/`.
    pub path: &'static str,
    /// What it holds, in words: "your SSH keys".
    pub words: &'static str,
}

const fn p(path: &'static str, words: &'static str) -> Place {
    Place { path, words }
}

/// The list, most specific first where one is inside another.
pub const PLACES: &[Place] = &[
    p(".ssh", "your SSH keys"),
    p(".gnupg", "your GPG keys"),
    p(".password-store", "your password store"),
    p(".local/share/keyrings", "your saved passwords (keyring)"),
    p(".local/share/kwalletd", "your saved passwords (KDE Wallet)"),
    p(".mozilla", "Firefox's saved logins and cookies"),
    p(".zen", "Zen's saved logins and cookies"),
    p(".librewolf", "LibreWolf's saved logins and cookies"),
    p(".config/google-chrome", "Chrome's saved logins and cookies"),
    p(".config/chromium", "Chromium's saved logins and cookies"),
    p(".config/BraveSoftware", "Brave's saved logins and cookies"),
    p(".config/microsoft-edge", "Edge's saved logins and cookies"),
    p(".config/vivaldi", "Vivaldi's saved logins and cookies"),
    p(".thunderbird", "Thunderbird's mail and passwords"),
    p(".config/discord", "Discord's sign-in"),
    p(".config/Slack", "Slack's sign-in"),
    p(".config/Signal", "Signal's messages and sign-in"),
    p(".local/share/TelegramDesktop", "Telegram's sign-in"),
    p(".config/Element", "Element's sign-in"),
    p(".aws", "your AWS keys"),
    p(".azure", "your Azure sign-in"),
    p(".config/gcloud", "your Google Cloud sign-in"),
    p(".kube", "your Kubernetes keys"),
    p(".docker", "your Docker sign-ins"),
    p(".netrc", "your saved web passwords (.netrc)"),
    p(".git-credentials", "your saved git passwords"),
    p(".config/gh", "your GitHub sign-in"),
    p(".npmrc", "your npm sign-in"),
    p(".pypirc", "your PyPI sign-in"),
    p(".cargo/credentials.toml", "your crates.io sign-in"),
    p(".cargo/credentials", "your crates.io sign-in"),
    p(".claude.json", "Claude Code's sign-in"),
    p(".claude", "Claude Code's sign-in and history"),
    p(".config/opencode", "OpenCode's settings and keys"),
    p(".radicle", "your Radicle keys"),
    p(
        ".local/share/gimbal-cache",
        "the key that signs Gimbal OS's packages",
    ),
    p(".electrum", "your Electrum wallet"),
    p(".bitcoin", "your Bitcoin wallet"),
    p(".ethereum", "your Ethereum wallet"),
    p(".config/Exodus", "your Exodus wallet"),
    // Last: these can hold many files, and a room shows only so many names.
    p(
        ".local/share/gimbal-restore",
        "the files a restore is putting back",
    ),
    // Versions 0.30 to 0.41 could keep the remote desktop password there.
    p(
        ".local/state/gimbal-manager",
        "Gimbal Manager's own records",
    ),
];

/// A `grep -E` pattern for lines naming any of the places (used on
/// strace's file lines as they're written, so the log stays small).
pub fn grep_pattern() -> String {
    let all: Vec<String> = PLACES.iter().map(|p| p.path.replace('.', "\\.")).collect();
    format!("/({})[/\"]", all.join("|"))
}

/// The protected place a home-relative path is in (`.ssh/id_ed25519` ->
/// `.ssh`), if any.
pub fn place_of(rel: &str) -> Option<&'static Place> {
    let rel = rel.trim_start_matches("./").trim_end_matches('/');
    PLACES.iter().find(|pl| {
        rel == pl.path
            || rel
                .strip_prefix(pl.path)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// The protected places a line names through the home folder: `~/.ssh`,
/// `$HOME/.ssh`, `${HOME}/.ssh`, `/home/NAME/.ssh`, `/root/.ssh`. `home`
/// is the home folder's real path, when known, matched as well.
pub fn named_in(line: &str, home: Option<&str>) -> Vec<&'static Place> {
    let mut prefixes: Vec<String> = vec!["~/".into(), "$HOME/".into(), "${HOME}/".into()];
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        prefixes.push(format!("{}/", h.trim_end_matches('/')));
    }
    let mut found: Vec<&'static Place> = Vec::new();
    let mut add = |rest: &str| {
        let end = rest
            .find(|c: char| c.is_whitespace() || "\"'`;|&)<>".contains(c))
            .unwrap_or(rest.len());
        if let Some(pl) = place_of(&rest[..end])
            && !found.iter().any(|f| f.path == pl.path)
        {
            found.push(pl);
        }
    };
    for pre in &prefixes {
        let mut from = 0;
        while let Some(i) = line[from..].find(pre.as_str()) {
            let at = from + i + pre.len();
            add(&line[at..]);
            from = at;
        }
    }
    // /home/NAME/… and /root/…
    let mut from = 0;
    while let Some(i) = line[from..].find("/home/") {
        let at = from + i + "/home/".len();
        if let Some(slash) = line[at..].find('/') {
            let name = &line[at..at + slash];
            if !name.is_empty() && !name.contains(char::is_whitespace) {
                add(&line[at + slash + 1..]);
            }
        }
        from = at;
    }
    if let Some(i) = line.find("/root/") {
        add(&line[i + "/root/".len()..]);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_found_by_path_and_inside() {
        assert_eq!(place_of(".ssh").unwrap().words, "your SSH keys");
        assert_eq!(place_of(".ssh/id_ed25519").unwrap().path, ".ssh");
        assert_eq!(place_of(".config/gh/hosts.yml").unwrap().path, ".config/gh");
        assert!(place_of(".sshd").is_none());
        assert!(place_of(".config").is_none());
        assert!(place_of("Documents").is_none());
        // `.claude.json` isn't taken for `.claude`, and the other way round.
        assert_eq!(place_of(".claude.json").unwrap().path, ".claude.json");
        assert_eq!(place_of(".claude/settings.json").unwrap().path, ".claude");
    }

    #[test]
    fn lines_name_places_every_way_a_script_writes_them() {
        let one = |l: &str| {
            named_in(l, Some("/home/kyle"))
                .iter()
                .map(|p| p.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(one("cat ~/.ssh/id_rsa"), [".ssh"]);
        assert_eq!(
            one("tar czf x.tgz $HOME/.mozilla ${HOME}/.aws"),
            [".mozilla", ".aws"]
        );
        assert_eq!(
            one("cp /home/kyle/.config/discord/Local\\ Storage /tmp"),
            [".config/discord"]
        );
        assert_eq!(one("ls /home/someone/.gnupg"), [".gnupg"]);
        assert_eq!(one("ls /root/.ssh"), [".ssh"]);
        assert_eq!(one("[ -d \"$HOME/.radicle\" ]"), [".radicle"]);
        assert!(one("cd ~/Downloads && ./install.sh").is_empty());
        assert!(one("echo ~/.sshconfig").is_empty());
        // Each place once.
        assert_eq!(one("cat ~/.ssh/a ~/.ssh/b"), [".ssh"]);
    }
}
