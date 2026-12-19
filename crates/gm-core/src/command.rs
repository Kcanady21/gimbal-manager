// SPDX-License-Identifier: GPL-3.0-or-later
//! Install commands pasted from a web page, such as
//! `curl -fsSL https://claude.ai/install.sh | bash`
//! (gimbal-manager-prompts/SCOPE-APPS.md, P6a). This reads the command; it
//! never runs it. Known installers are matched against gimbal-nix's index
//! (`nixindex::Index::for_command`) and offered as their NixOS version.

/// What a pasted command (or bare link) contains.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    /// Every http(s) link in it, as typed.
    pub urls: Vec<String>,
    /// It pipes into a shell (`| bash`, `| sh`, `| sudo bash`...).
    pub pipes_to_shell: bool,
    /// It runs something with sudo (or doas).
    pub uses_sudo: bool,
    /// Shell variables it sets for the installer, `NAME=value` words in
    /// order (`curl -fsS https://dl.brave.com/install.sh | FLAVOR=origin
    /// sh` -> FLAVOR=origin), quotes taken off the value.
    pub vars: Vec<(String, String)>,
}

/// Whether the command box's Check can run `text` (M48 E1): any command
/// that runs something, with or without a web link. Empty text and a lone
/// `#` comment can't.
pub fn runs_something(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty() && !t.starts_with('#')
}

/// A name for a command with no web link (M48 E2): the folder a `git
/// clone`/`rad clone` made (its last plain word before `&&`, `;` or `|`,
/// a link's last part without `.git`), else the first program's name.
pub fn name_without_link(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let end = |w: &&str| matches!(*w, "&&" | "||" | ";" | "|");
    if let Some(i) = words.iter().position(|w| *w == "clone") {
        let after: Vec<&str> = words[i + 1..]
            .iter()
            .take_while(|w| !end(w))
            .copied()
            .collect();
        if let Some(last) = after.iter().rev().find(|w| !w.starts_with('-')) {
            let base = last
                .trim_end_matches('/')
                .rsplit(['/', ':'])
                .next()
                .unwrap_or(last);
            let base = base.strip_suffix(".git").unwrap_or(base);
            if !base.is_empty() {
                return base.to_string();
            }
        }
    }
    // Shell words and wrappers aren't the program: `command -v cowsay ||
    // …` is about cowsay, `sudo bash setup.sh` about setup.sh.
    const SHELL: &[&str] = &[
        "command", "if", "then", "for", "do", "while", "set", "export", "cd", "sudo", "env",
        "exec", "bash", "sh", "eval", "source", ".", "!", "{", "(", "[", "[[", "test", "time",
        "nice", "nohup",
    ];
    words
        .iter()
        .map(|w| w.trim_matches(['\'', '"']))
        .find(|w| assignment(w).is_none() && !w.starts_with('-') && !SHELL.contains(w) && !end(w))
        .map(|w| w.rsplit('/').next().unwrap_or(w).to_string())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| "installer".into())
}

/// A `NAME=value` word: a shell variable assignment.
fn assignment(word: &str) -> Option<(String, String)> {
    let (name, value) = word.split_once('=')?;
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let value = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(value);
    Some((name.to_string(), value.to_string()))
}

/// Characters that end a link inside a shell command.
fn ends_link(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | ')' | '(' | '|' | ';' | '&' | '<' | '>'
        )
}

/// curl and wget options whose value is the next word.
const VALUE_OPTIONS: &[&str] = &[
    "-o",
    "--output",
    "-H",
    "--header",
    "-A",
    "--user-agent",
    "-u",
    "--user",
    "-d",
    "--data",
    "-e",
    "--referer",
    "-x",
    "--proxy",
    "--proto",
    "-w",
    "--write-out",
    "-m",
    "--max-time",
    "--connect-timeout",
    "--retry",
    "-T",
    "--upload-file",
    "-X",
    "--request",
    "-b",
    "--cookie",
    "-c",
    "--cookie-jar",
    "-K",
    "--config",
    "-O",
    "-P",
    "--directory-prefix",
    "--output-document",
];

/// The first argument of each curl or wget that's a link without a scheme:
/// a host with a dot, then an optional path.
fn bare_links(words: &[&str]) -> Vec<String> {
    let clean = |w: &str| {
        w.trim_matches(|c| matches!(c, '"' | '\'' | '$' | '`'))
            .to_string()
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = clean(words[i]);
        let base = w.rsplit('/').next().unwrap_or(&w).to_string();
        if base == "curl" || base == "wget" {
            let mut j = i + 1;
            while j < words.len() {
                let a = clean(words[j]);
                if VALUE_OPTIONS.contains(&a.as_str()) {
                    j += 2;
                    continue;
                }
                if a.starts_with('-') || a.is_empty() {
                    j += 1;
                    continue;
                }
                let host = a.split('/').next().unwrap_or_default();
                let looks_like_host = !a.contains("://")
                    && host.contains('.')
                    && !host.starts_with('.')
                    && host.rsplit('.').next().is_some_and(|tld| {
                        tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic())
                    })
                    && a.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-._~/:%?=&+".contains(c));
                if looks_like_host {
                    out.push(a);
                }
                break;
            }
            i = j;
        }
        i += 1;
    }
    out
}

pub fn parse(text: &str) -> Parsed {
    let mut urls = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("http://").or_else(|| rest.find("https://")) {
        // The earliest of the two.
        let i = match (rest.find("http://"), rest.find("https://")) {
            (Some(a), Some(b)) => a.min(b),
            _ => i,
        };
        let tail = &rest[i..];
        let end = tail.find(ends_link).unwrap_or(tail.len());
        urls.push(tail[..end].to_string());
        rest = &tail[end..];
    }
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || matches!(c, '|' | ';' | '&' | '(' | ')'))
        .filter(|w| !w.is_empty())
        .collect();
    // A link without its scheme after curl or wget (chezmoi's documented
    // `sh -c "$(curl -fsLS get.chezmoi.io)"`): curl and wget take it as
    // https. Found by the install-script test set (P6c4).
    for link in bare_links(&words) {
        let full = format!("https://{link}");
        if !urls.iter().any(|u| normalize(u) == normalize(&full)) {
            urls.push(full);
        }
    }
    let uses_sudo = words.iter().any(|w| matches!(*w, "sudo" | "doas"));
    let vars = words.iter().filter_map(|w| assignment(w)).collect();
    let pipes_to_shell = text.split('|').skip(1).any(|segment| {
        segment
            .split_whitespace()
            .find(|w| !matches!(*w, "sudo" | "doas" | "-E" | "env") && assignment(w).is_none())
            .is_some_and(|w| {
                let base = w.rsplit('/').next().unwrap_or(w);
                matches!(base, "sh" | "bash" | "zsh" | "dash" | "fish")
            })
    });
    Parsed {
        urls,
        pipes_to_shell,
        uses_sudo,
        vars,
    }
}

impl Parsed {
    /// The value the command gives a variable, if it sets it.
    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A link without its scheme, a leading `www.`, the query and fragment,
/// and a trailing `/`: `https://www.Example.com/install.sh?x=1` ->
/// `example.com/install.sh`. The host is lowercased; the path keeps its
/// case.
pub fn normalize(url: &str) -> String {
    let no_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let no_query = no_scheme.split(['?', '#']).next().unwrap_or(no_scheme);
    let (host, path) = no_query.split_once('/').unwrap_or((no_query, ""));
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let joined = if path.is_empty() {
        host
    } else {
        format!("{host}/{path}")
    };
    joined.trim_end_matches('/').to_string()
}

/// Whether a normalized link falls under an index key: the key itself, or
/// the key followed by `/` (so `astral.sh/uv` matches
/// `astral.sh/uv/install.sh` but not `astral.sh/uvx`).
pub fn matches_key(normalized: &str, key: &str) -> bool {
    normalized == key
        || normalized
            .strip_prefix(key)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_without_its_scheme_after_curl_or_wget_is_found() {
        let p = parse(r#"sh -c "$(curl -fsLS get.chezmoi.io)""#);
        assert_eq!(p.urls, ["https://get.chezmoi.io"]);
        let p = parse("wget -qO- example.com/install.sh | sh");
        assert_eq!(p.urls, ["https://example.com/install.sh"]);
        // An option's value isn't the link; a link with its scheme isn't
        // found twice.
        let p = parse("curl -o install.sh -fsSL https://astral.sh/uv/install.sh");
        assert_eq!(p.urls, ["https://astral.sh/uv/install.sh"]);
        // (Words are split on spaces, so a quoted option value with a
        // space in it would be misread; install commands don't use one.)
        let p = parse("curl -A gimbal get.example.org/a.sh -o out.sh");
        assert_eq!(p.urls, ["https://get.example.org/a.sh"]);
        // Not a host: a local file, a variable.
        assert!(parse("curl -fsSL ./install.sh | sh").urls.is_empty());
        assert!(parse("curl -fsSL $URL | sh").urls.is_empty());
        assert!(parse("bash install.sh").urls.is_empty());
        // M48 E1: no link is fine; nothing to run isn't.
        assert!(runs_something("bash install.sh"));
        assert!(runs_something(
            "  rad clone rad:z2K8 PengVIn && ./PengVIn/install.sh "
        ));
        assert!(!runs_something("   "));
        assert!(!runs_something("# just a note"));
        // M48 E2: named after the folder it clones into.
        assert_eq!(
            name_without_link(
                "PATH=\"$HOME/.radicle/bin:$PATH\" rad clone --scope followed --timeout 90s --signed-refs-feature-level parent rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b PengVIn && ./PengVIn/install.sh"
            ),
            "PengVIn"
        );
        assert_eq!(
            name_without_link("git clone https://codeberg.org/x/tool.git && cd tool && make"),
            "tool"
        );
        assert_eq!(name_without_link("FOO=1 ./setup.sh --user"), "setup.sh");
        assert_eq!(
            name_without_link("command -v cowsay >/dev/null || { echo hi; exit 12; }"),
            "cowsay"
        );
        assert_eq!(
            name_without_link("sudo bash ./get-thing.sh"),
            "get-thing.sh"
        );
        assert_eq!(name_without_link("-- --"), "installer");
    }

    #[test]
    fn links_and_the_shell_pipe_are_found() {
        let p = parse("curl -fsSL https://claude.ai/install.sh | bash");
        assert_eq!(p.urls, ["https://claude.ai/install.sh"]);
        assert!(p.pipes_to_shell && !p.uses_sudo);

        let p = parse(r#"sh -c "$(curl -fsSL 'https://astral.sh/uv/install.sh')""#);
        assert_eq!(p.urls, ["https://astral.sh/uv/install.sh"]);

        let p = parse("curl -sSL https://get.docker.com | sudo -E sh");
        assert!(p.pipes_to_shell && p.uses_sudo);

        let p = parse("wget -qO- https://a.example/x.sh | /bin/bash -s -- --yes");
        assert!(p.pipes_to_shell);

        let p =
            parse(r#"curl -fsS https://dl.brave.com/install.sh | FLAVOR="origin" CHANNEL=beta sh"#);
        assert!(p.pipes_to_shell, "variables before the shell");
        assert_eq!(p.var("FLAVOR"), Some("origin"));
        assert_eq!(p.var("CHANNEL"), Some("beta"));
        assert_eq!(p.var("HOME"), None);
        let p = parse("curl -fsSL https://a.example/i.sh?x=1 | sudo -E env A_1='b' bash --x=2");
        assert!(p.pipes_to_shell);
        assert_eq!(p.vars, [("A_1".to_string(), "b".to_string())]);

        let p = parse("https://bun.sh/install");
        assert_eq!(p.urls, ["https://bun.sh/install"]);
        assert!(!p.pipes_to_shell);

        assert_eq!(parse("echo hello").urls.len(), 0);
        assert_eq!(
            parse("curl http://a.example/1 && curl https://b.example/2;").urls,
            ["http://a.example/1", "https://b.example/2"]
        );
    }

    #[test]
    fn links_normalize_and_match_whole_path_parts() {
        assert_eq!(
            normalize("https://www.Claude.AI/install.sh?x=1#top"),
            "claude.ai/install.sh"
        );
        assert_eq!(normalize("http://astral.sh/uv/"), "astral.sh/uv");
        assert_eq!(normalize("https://bun.sh"), "bun.sh");
        assert!(matches_key("astral.sh/uv/install.sh", "astral.sh/uv"));
        assert!(matches_key("claude.ai/install.sh", "claude.ai/install.sh"));
        assert!(!matches_key("astral.sh/uvx/install.sh", "astral.sh/uv"));
        assert!(!matches_key(
            "claude.ai/install.sh.evil",
            "claude.ai/install.sh"
        ));
        assert!(!matches_key(
            "evil.claude.ai.example/install.sh",
            "claude.ai/install.sh"
        ));
    }
}
