// SPDX-License-Identifier: GPL-3.0-or-later
//! Apps from a project's own flake (M49;
//! gimbal-manager-prompts/M49-apps-from-a-flake.md): recognising a flake in
//! a pasted command or link, the rules gimbald checks an entry by, the
//! locked reference gimbal-nix builds from, and `nix flake metadata`'s and
//! `nix flake show`'s answers as data. Nothing here runs Nix.

use serde::Deserialize;

/// The public seed Radicle ids are read through (M49 A1, Kyle's choice 1:
/// yes): its git HTTPS serves every repository it seeds.
pub const RADICLE_SEED: &str = "https://iris.radicle.network";

/// What a command or link names, before anything is fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The flake's address as Nix takes it: `github:o/r`, `gitlab:o/r`,
    /// `sourcehut:~o/r`, or `git+https://…`. No `ref`, `rev` or `#attr`.
    pub url: String,
    /// A branch or tag it named (`github:o/r/v1`, `?ref=dev`).
    pub r#ref: Option<String>,
    /// The package it named after `#`.
    pub attr: Option<String>,
    /// It was named as a flake (`nix run …`, `github:…`): no need to look
    /// for a `flake.nix` first. A plain repo link, a `git clone` or a
    /// Radicle id is only a flake if the repo has one.
    pub sure: bool,
    /// It came from a Radicle id, read through `RADICLE_SEED` (the review
    /// says Radicle's own signature check isn't done).
    pub radicle: bool,
}

/// Words of a command, split on spaces, quotes taken off.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(['\'', '"']).to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// `owner/repo` path parts that are plain (GitHub-style names).
fn plain_part(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 100
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
        && p != "."
        && p != ".."
}

/// A branch, tag or attribute name.
fn plain_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+'))
        && !s.contains("..")
        && !s.starts_with('/')
        && !s.starts_with('-')
}

/// A flake reference as typed (`github:o/r/ref#attr`,
/// `git+https://host/x.git?ref=dev#pkg`), if it's one Gimbal accepts.
pub fn parse_ref(text: &str) -> Option<Found> {
    let (main, attr) = match text.split_once('#') {
        Some((m, a)) => (m, Some(a)),
        None => (text, None),
    };
    let attr = match attr {
        Some(a) => {
            // `packages.x86_64-linux.foo` -> `foo`; `.#foo` style is a path.
            let a = a.rsplit('.').next().unwrap_or(a);
            if !plain_name(a) || a.contains('/') {
                return None;
            }
            Some(a.to_string())
        }
        None => None,
    };
    let (base, query) = match main.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (main, None),
    };
    let mut r#ref = None;
    if let Some(q) = query {
        for kv in q.split('&') {
            match kv.split_once('=') {
                Some(("ref", v)) if plain_name(v) => r#ref = Some(v.to_string()),
                // A rev or narHash someone typed: Gimbal locks it itself.
                Some(("rev" | "narHash" | "dir" | "submodules", _)) => return None,
                _ => {}
            }
        }
    }
    for scheme in ["github:", "gitlab:", "sourcehut:"] {
        if let Some(rest) = base.strip_prefix(scheme) {
            let parts: Vec<&str> = rest.split('/').collect();
            let (owner, repo, tail) = match parts.as_slice() {
                [o, r] => (*o, *r, None),
                [o, r, t @ ..] if !t.is_empty() => (*o, *r, Some(t.join("/"))),
                _ => return None,
            };
            if !plain_part(owner) || !plain_part(repo) {
                return None;
            }
            if let Some(t) = tail {
                if !plain_name(&t) {
                    return None;
                }
                r#ref = Some(t);
            }
            return Some(Found {
                url: format!("{scheme}{owner}/{repo}"),
                r#ref,
                attr,
                sure: true,
                radicle: false,
            });
        }
    }
    if let Some(rest) = base.strip_prefix("git+https://") {
        let host = rest.split('/').next().unwrap_or("");
        if host.is_empty()
            || rest.contains(' ')
            || !rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.~/:%".contains(c))
        {
            return None;
        }
        return Some(Found {
            url: format!("git+https://{}", rest.trim_end_matches('/')),
            r#ref,
            attr,
            sure: true,
            radicle: false,
        });
    }
    None
}

/// A web link to a repository, as a flake address to look in (`https://
/// github.com/o/r` -> `github:o/r`; Codeberg and other hosts ->
/// `git+https://…`). Only a repository's own page, not a file in it.
pub fn repo_link(link: &str) -> Option<Found> {
    let rest = link.strip_prefix("https://")?;
    let rest = rest.trim_end_matches('/');
    let parts: Vec<&str> = rest.split('/').collect();
    let (host, owner, repo) = match parts.as_slice() {
        [h, o, r] => (*h, *o, *r),
        _ => return None,
    };
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    if !plain_part(owner) || !plain_part(repo) || host.is_empty() {
        return None;
    }
    let url = match host {
        "github.com" => format!("github:{owner}/{repo}"),
        "gitlab.com" => format!("gitlab:{owner}/{repo}"),
        _ => format!("git+https://{host}/{owner}/{repo}"),
    };
    Some(Found {
        url,
        r#ref: None,
        attr: None,
        sure: false,
        radicle: false,
    })
}

/// A Radicle id (`rad:z2K8…`) read through the public seed's git HTTPS.
pub fn radicle(id: &str) -> Option<Found> {
    let rid = id.strip_prefix("rad:")?;
    let ok = rid.starts_with('z')
        && rid.len() >= 20
        && rid.len() <= 64
        && rid.chars().all(|c| c.is_ascii_alphanumeric());
    ok.then(|| Found {
        url: format!("git+{RADICLE_SEED}/{rid}.git"),
        r#ref: None,
        attr: None,
        sure: false,
        radicle: true,
    })
}

/// The flake a pasted command or link names (M49 A1), if any:
/// - `nix run|shell|build|profile install|profile add <ref>`;
/// - a bare flake reference;
/// - `git clone <repo>` or `rad clone <rad:id>`, or a repo link or Radicle
///   id on its own (these only if the repo has a `flake.nix`: `sure` is
///   false).
pub fn recognise(text: &str) -> Option<Found> {
    let w = words(text);
    // nix … <ref>
    if let Some(i) = w.iter().position(|x| x == "nix" || x.ends_with("/nix")) {
        let rest: Vec<&String> = w[i + 1..].iter().collect();
        let verb_end = match rest.as_slice() {
            [v, ..] if *v == "run" || *v == "shell" || *v == "build" => 1,
            [p, v, ..] if *p == "profile" && (*v == "install" || *v == "add") => 2,
            _ => 0,
        };
        // Options before the verb (`--extra-experimental-features 'a b'`).
        let verb_at = (0..rest.len()).find(|&k| {
            matches!(rest[k].as_str(), "run" | "shell" | "build")
                || (rest[k] == "profile"
                    && rest
                        .get(k + 1)
                        .is_some_and(|v| *v == "install" || *v == "add"))
        });
        if let Some(k) = verb_at.or((verb_end > 0).then_some(0)) {
            let skip = if rest[k] == "profile" { 2 } else { 1 };
            if let Some(r) = rest[k + skip..]
                .iter()
                .find(|x| !x.starts_with('-') && x.contains(':'))
            {
                return parse_ref(r);
            }
        }
        return None;
    }
    // git clone <link> / rad clone <rad:id>
    if let Some(i) = w.iter().position(|x| x == "clone") {
        for x in &w[i + 1..] {
            if matches!(x.as_str(), "&&" | "||" | ";" | "|") {
                break;
            }
            if let Some(f) = radicle(x).or_else(|| repo_link(x)) {
                return Some(f);
            }
        }
        return None;
    }
    // A single word: a flake reference, a repo link or a Radicle id.
    if let [one] = w.as_slice() {
        return parse_ref(one)
            .or_else(|| radicle(one))
            .or_else(|| repo_link(one));
    }
    None
}

/// Whether gimbald may take an entry's `url` (M49 C3): GitHub, GitLab,
/// SourceHut, or git over HTTPS; never a local path, SSH or plain HTTP.
pub fn url_ok(url: &str) -> bool {
    parse_ref(url).is_some_and(|f| f.url == url && f.r#ref.is_none() && f.attr.is_none())
}

/// A commit id: 40 lowercase hex digits.
pub fn rev_ok(rev: &str) -> bool {
    rev.len() == 40
        && rev
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// A Nix SRI sha256 hash (`sha256-` and 44 base64 characters).
pub fn nar_hash_ok(h: &str) -> bool {
    h.strip_prefix("sha256-").is_some_and(|b| {
        b.len() == 44
            && b.ends_with('=')
            && b.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
    })
}

/// A package attribute or program name gimbald accepts.
pub fn name_ok(s: &str) -> bool {
    plain_name(s) && !s.contains('/')
}

/// The flake reference with its branch, as Nix takes it, for looking up
/// the newest commit (`github:o/r/dev`, `git+https://…?ref=dev`).
pub fn with_ref(url: &str, r#ref: Option<&str>) -> String {
    match r#ref {
        None => url.to_string(),
        Some(r) if url.starts_with("git+") => format!("{url}?ref={r}"),
        Some(r) => format!("{url}/{r}"),
    }
}

/// The exact, locked reference (M49 B2, C4): what's built and what
/// gimbal-nix's `builtins.getFlake` evaluates in pure mode. The commit id
/// locks it (Nix 2.35 refuses a `narHash` in a git URL, and the commit
/// already names the content); `narHash` is kept in the entry as a record.
pub fn locked(url: &str, rev: &str) -> String {
    if url.starts_with("git+") {
        format!("{url}?rev={rev}")
    } else {
        format!("{url}/{rev}")
    }
}

/// An app's package at its commit, as `nix build` and `nix eval` take it,
/// on this kind of computer.
pub fn installable(app: &crate::apps::FlakeApp) -> String {
    format!(
        "{}#packages.{}-linux.\"{}\"",
        locked(&app.url, &app.rev),
        std::env::consts::ARCH,
        app.attr
    )
}

/// `nix flake metadata --json`'s parts Gimbal uses.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Metadata {
    #[serde(default)]
    pub description: String,
    /// The fetched source in the store.
    #[serde(default)]
    pub path: String,
    #[serde(default, rename = "lastModified")]
    pub last_modified: u64,
    pub locked: Locked,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Locked {
    pub rev: String,
    #[serde(rename = "narHash")]
    pub nar_hash: String,
}

pub fn parse_metadata(json: &str) -> Option<Metadata> {
    let m: Metadata = serde_json::from_str(json).ok()?;
    (rev_ok(&m.locked.rev) && nar_hash_ok(&m.locked.nar_hash)).then_some(m)
}

/// One package `nix flake show --json` lists for this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub attr: String,
    pub description: String,
}

/// The packages for `system` in `nix flake show --json`'s answer (M49 B1),
/// `default` first. Nothing else it offers is used.
pub fn packages(show_json: &str, system: &str) -> Vec<Package> {
    let v: serde_json::Value = match serde_json::from_str(show_json) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let Some(map) = v
        .get("packages")
        .and_then(|p| p.get(system))
        .and_then(|s| s.as_object())
    else {
        return Vec::new();
    };
    let mut out: Vec<Package> = map
        .iter()
        .filter(|(k, _)| name_ok(k))
        .map(|(k, v)| Package {
            attr: k.clone(),
            description: v
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_string(),
        })
        .collect();
    out.sort_by_key(|p| (p.attr != "default", p.attr.clone()));
    out
}

/// The package Gimbal picks without asking: the one named, `default`, or
/// the only one. `None` when the person has to choose.
pub fn pick(packages: &[Package], named: Option<&str>) -> Option<String> {
    if let Some(n) = named {
        return packages
            .iter()
            .find(|p| p.attr == n)
            .map(|p| p.attr.clone());
    }
    match packages {
        [one] => Some(one.attr.clone()),
        _ => packages
            .iter()
            .find(|p| p.attr == "default")
            .map(|p| p.attr.clone()),
    }
}

/// Where a flake comes from, for the review and the Library: "github.com ·
/// owner/repo", "iris.radicle.network · PengVIn".
pub fn from_words(url: &str, name: &str) -> String {
    if let Some(rest) = url.strip_prefix("github:") {
        return format!("github.com · {rest}");
    }
    if let Some(rest) = url.strip_prefix("gitlab:") {
        return format!("gitlab.com · {rest}");
    }
    if let Some(rest) = url.strip_prefix("sourcehut:") {
        return format!("git.sr.ht · {rest}");
    }
    let rest = url.strip_prefix("git+https://").unwrap_or(url);
    let host = rest.split('/').next().unwrap_or(rest);
    if host == RADICLE_SEED.trim_start_matches("https://") {
        return format!("{host} · {name}");
    }
    let path = rest[host.len()..].trim_start_matches('/');
    format!("{host} · {}", path.strip_suffix(".git").unwrap_or(path))
}

/// An id for the Library and `apps.json`: `flake-` and the name, made safe.
pub fn app_id(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    format!("flake-{}", if slug.is_empty() { "app" } else { &slug })
}

/// A name for a flake app (M49 C1, with M47's spirit): the folder a `git
/// clone`/`rad clone` made, else the project's own description up to its
/// first colon ("PengVIn: the title on Linux…" -> "PengVIn"), else the
/// repository's name, else the package.
pub fn guess_name(command: &str, found: &Found, description: &str, attr: &str) -> String {
    if command.split_whitespace().any(|w| w == "clone") {
        let n = crate::command::name_without_link(command);
        if n != "installer" && !n.is_empty() {
            return n;
        }
    }
    if let Some((head, _)) = description.split_once(':') {
        let head = head.trim();
        if !head.is_empty() && head.len() <= 40 && !head.contains("  ") {
            return head.to_string();
        }
    }
    if !found.radicle {
        let last = found
            .url
            .trim_end_matches('/')
            .rsplit(['/', ':'])
            .next()
            .unwrap_or("");
        let last = last.strip_suffix(".git").unwrap_or(last);
        if !last.is_empty() {
            return last.to_string();
        }
    }
    if attr == "default" || attr.is_empty() {
        "App".into()
    } else {
        attr.to_string()
    }
}

/// The repository's web address for `git ls-remote` (D4: its branches).
pub fn git_url(url: &str) -> Option<String> {
    if let Some(r) = url.strip_prefix("github:") {
        return Some(format!("https://github.com/{r}"));
    }
    if let Some(r) = url.strip_prefix("gitlab:") {
        return Some(format!("https://gitlab.com/{r}"));
    }
    if let Some(r) = url.strip_prefix("sourcehut:") {
        return Some(format!("https://git.sr.ht/{r}"));
    }
    url.strip_prefix("git+").map(str::to_string)
}

/// Branch names from `git ls-remote --heads`'s lines, the plain ones only.
pub fn branches(ls_remote: &str) -> Vec<String> {
    let mut v: Vec<String> = ls_remote
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1)?.strip_prefix("refs/heads/"))
        .filter(|b| plain_name(b))
        .map(str::to_string)
        .collect();
    v.sort();
    v.dedup();
    v
}

/// What's wrong with a flake entry, in plain words, or `None` (M49 C3):
/// gimbald refuses an entry that fails any check, and gimbal-nix checks the
/// same again.
pub fn entry_problem(app: &crate::apps::FlakeApp) -> Option<String> {
    let text_ok =
        |t: &str, max: usize| !t.is_empty() && t.len() <= max && !t.chars().any(char::is_control);
    let slug = app.id.strip_prefix("flake-").unwrap_or("");
    if slug.is_empty()
        || slug.len() > 64
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Some("That isn't a name Gimbal gives apps from a flake.".into());
    }
    if !text_ok(&app.name, 100) {
        return Some("The app's name is empty or too long.".into());
    }
    if !url_ok(&app.url) {
        return Some(format!(
            "Gimbal only installs flakes from GitHub, GitLab, SourceHut or a git link over HTTPS, not {}.",
            app.url
        ));
    }
    if !app.r#ref.is_empty() && !plain_name(&app.r#ref) {
        return Some("That isn't a branch name Gimbal takes.".into());
    }
    if !rev_ok(&app.rev) {
        return Some("The commit isn't a full commit id.".into());
    }
    if !nar_hash_ok(&app.nar_hash) {
        return Some("The flake's hash isn't one Nix gave.".into());
    }
    if !name_ok(&app.attr) {
        return Some("That isn't a package name Gimbal takes.".into());
    }
    if let Some(m) = &app.menu {
        let word_ok = |w: &String| {
            !w.is_empty()
                && w.len() <= 200
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.,:=+@%/-".contains(c))
        };
        if !text_ok(&m.name, 100)
            || !name_ok(&m.program)
            || m.args.len() > 8
            || !m.args.iter().all(word_ok)
            || (!m.icon.is_empty() && !name_ok(&m.icon))
        {
            return Some("The menu entry has a name, program or words Gimbal doesn't take.".into());
        }
    }
    if app.instead_of.len() > 2000 || app.instead_of.chars().any(char::is_control) {
        return Some("The command it came from is too long.".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const PENGVIN: &str = "git+https://iris.radicle.network/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git";

    #[test]
    fn commands_and_links_that_name_a_flake() {
        let f = recognise("nix run github:owner/tool#gui").unwrap();
        assert_eq!(f.url, "github:owner/tool");
        assert_eq!(f.attr.as_deref(), Some("gui"));
        assert!(f.sure);
        let f = recognise(
            "nix --extra-experimental-features 'nix-command flakes' profile install gitlab:o/r/v2#pkg",
        )
        .unwrap();
        assert_eq!(
            (f.url.as_str(), f.r#ref.as_deref()),
            ("gitlab:o/r", Some("v2"))
        );
        let f = recognise("nix build 'git+https://codeberg.org/o/r.git?ref=dev'").unwrap();
        assert_eq!(f.url, "git+https://codeberg.org/o/r.git");
        assert_eq!(f.r#ref.as_deref(), Some("dev"));
        assert_eq!(recognise("github:o/r").unwrap().url, "github:o/r");
        // A repo link or a clone: only if the repo has a flake.
        let f = recognise("https://github.com/o/r").unwrap();
        assert_eq!(f.url, "github:o/r");
        assert!(!f.sure);
        let f =
            recognise("git clone https://codeberg.org/o/r.git && cd r && ./install.sh").unwrap();
        assert_eq!(f.url, "git+https://codeberg.org/o/r");
        // PengVIn's command: its Radicle id, read through the seed.
        let f = recognise(
            "PATH=\"$HOME/.radicle/bin:$PATH\" rad clone --scope followed --timeout 90s --signed-refs-feature-level parent rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b PengVIn && ./PengVIn/install.sh",
        )
        .unwrap();
        assert_eq!(f.url, PENGVIN);
        assert!(f.radicle && !f.sure);
        assert_eq!(
            recognise("rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b").unwrap().url,
            PENGVIN
        );
    }

    #[test]
    fn what_isnt_a_flake_gimbal_takes() {
        for t in [
            "curl -fsSL https://example.com/install.sh | sh",
            "nix run .#app",
            "nix run path:/home/me/x",
            "nix run git+ssh://git@github.com/o/r",
            "nix run git+file:///tmp/x",
            "nix run 'github:o/r?rev=0123456789012345678901234567890123456789'",
            "https://github.com/o/r/blob/main/install.sh",
            "rad:notanid",
            "github:o/../x",
        ] {
            assert!(recognise(t).is_none(), "{t}");
        }
    }

    #[test]
    fn gimbald_checks_each_field() {
        assert!(url_ok("github:o/r"));
        assert!(url_ok(PENGVIN));
        assert!(!url_ok("github:o/r/dev"));
        assert!(!url_ok("git+http://x/y"));
        assert!(!url_ok("path:/etc"));
        assert!(rev_ok("9293224623de3e6800214d2cdaad20cc475cdb5d"));
        assert!(!rev_ok("9293224623DE3e6800214d2cdaad20cc475cdb5d"));
        assert!(!rev_ok("main"));
        assert!(nar_hash_ok(
            "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY="
        ));
        assert!(!nar_hash_ok("sha256-short="));
        assert!(name_ok("pengvin") && name_ok("default"));
        assert!(!name_ok("a/b") && !name_ok("-x") && !name_ok("x y"));
    }

    #[test]
    fn locked_references() {
        let rev = "9293224623de3e6800214d2cdaad20cc475cdb5d";
        assert_eq!(locked(PENGVIN, rev), format!("{PENGVIN}?rev={rev}"));
        assert_eq!(locked("github:o/r", rev), format!("github:o/r/{rev}"));
        assert_eq!(with_ref("github:o/r", Some("dev")), "github:o/r/dev");
        assert_eq!(
            with_ref(PENGVIN, Some("unstable")),
            format!("{PENGVIN}?ref=unstable")
        );
        assert_eq!(with_ref(PENGVIN, None), PENGVIN);
    }

    // PengVIn's real answers (Dec 18, nix 2.35.6), trimmed.
    #[test]
    fn nix_answers_as_data() {
        let m = parse_metadata(r#"{"description":"PengVIn: the title on Linux over patched RADV","lastModified":1797625735,"locked":{"lastModified":1797625735,"narHash":"sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY=","rev":"9293224623de3e6800214d2cdaad20cc475cdb5d","type":"git","url":"https://iris.radicle.network/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git"}}"#).unwrap();
        assert_eq!(m.locked.rev, "9293224623de3e6800214d2cdaad20cc475cdb5d");
        assert_eq!(m.last_modified, 1797625735);
        assert!(parse_metadata(r#"{"locked":{"rev":"x","narHash":"y"}}"#).is_none());
        let show = r#"{"devShells":{},"packages":{"x86_64-linux":{"pengvin":{"description":"PengVIn runner","name":"pengvin-0.3.0","type":"derivation"},"default":{"description":"PengVIn runner","name":"pengvin-0.3.0","type":"derivation"}}}}"#;
        let p = packages(show, "x86_64-linux");
        assert_eq!(
            p.iter().map(|p| p.attr.as_str()).collect::<Vec<_>>(),
            ["default", "pengvin"]
        );
        assert_eq!(pick(&p, None).as_deref(), Some("default"));
        assert_eq!(pick(&p, Some("pengvin")).as_deref(), Some("pengvin"));
        assert_eq!(pick(&p, Some("nope")), None);
        let two = [
            Package {
                attr: "a".into(),
                description: String::new(),
            },
            Package {
                attr: "b".into(),
                description: String::new(),
            },
        ];
        assert_eq!(pick(&two, None), None);
        assert!(packages(show, "aarch64-linux").is_empty());
    }

    fn pengvin() -> crate::apps::FlakeApp {
        crate::apps::FlakeApp {
            id: "flake-pengvin".into(),
            name: "PengVIn".into(),
            url: PENGVIN.into(),
            r#ref: String::new(),
            rev: "9293224623de3e6800214d2cdaad20cc475cdb5d".into(),
            nar_hash: "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY=".into(),
            last_modified: 1797625735,
            attr: "pengvin".into(),
            menu: Some(crate::apps::FlakeMenu {
                name: "PengVIn".into(),
                program: "pengvin".into(),
                args: vec!["gui".into()],
                icon: String::new(),
            }),
            instead_of: "rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b".into(),
        }
    }

    #[test]
    fn an_entry_is_checked_field_by_field() {
        assert_eq!(entry_problem(&pengvin()), None);
        let bad = |f: fn(&mut crate::apps::FlakeApp)| {
            let mut a = pengvin();
            f(&mut a);
            entry_problem(&a).is_some()
        };
        assert!(bad(|a| a.id = "pengvin".into()));
        assert!(bad(|a| a.id = "flake-Peng VIn".into()));
        assert!(bad(|a| a.url = "path:/etc".into()));
        assert!(bad(|a| a.url = format!("{PENGVIN}?rev=x")));
        assert!(bad(|a| a.r#ref = "../x".into()));
        assert!(bad(|a| a.rev = "main".into()));
        assert!(bad(|a| a.nar_hash = "sha1-x".into()));
        assert!(bad(|a| a.attr = "packages.x86_64-linux.a b".into()));
        assert!(bad(
            |a| a.menu.as_mut().unwrap().args = vec!["gui; rm -rf ~".into()]
        ));
        assert!(bad(
            |a| a.menu.as_mut().unwrap().program = "../bin/sh".into()
        ));
        assert!(bad(
            |a| a.menu.as_mut().unwrap().name = "a\nExec=evil".into()
        ));
        assert!(!bad(|a| a.r#ref = "unstable".into()));
        assert!(!bad(|a| a.menu = None));
    }

    #[test]
    fn names_and_branches() {
        let cmd = "rad clone --scope followed rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b PengVIn && ./PengVIn/install.sh";
        let f = recognise(cmd).unwrap();
        assert_eq!(guess_name(cmd, &f, "", "default"), "PengVIn");
        let f = recognise("rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b").unwrap();
        assert_eq!(
            guess_name(
                "rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b",
                &f,
                "PengVIn: the title on Linux over patched RADV",
                "default"
            ),
            "PengVIn"
        );
        assert_eq!(
            guess_name("rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b", &f, "", "pengvin"),
            "pengvin"
        );
        let f = recognise("github:o/tool").unwrap();
        assert_eq!(guess_name("github:o/tool", &f, "A tool", "default"), "tool");
        assert_eq!(
            git_url("github:o/r").as_deref(),
            Some("https://github.com/o/r")
        );
        assert_eq!(
            git_url(PENGVIN).as_deref(),
            Some("https://iris.radicle.network/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git")
        );
        assert_eq!(
            branches(
                "abc\trefs/heads/main\ndef\trefs/heads/unstable\n0\trefs/heads/../x\n1\trefs/tags/v1\n"
            ),
            ["main", "unstable"]
        );
    }

    #[test]
    fn where_it_comes_from_and_its_id() {
        assert_eq!(
            from_words(PENGVIN, "PengVIn"),
            "iris.radicle.network · PengVIn"
        );
        assert_eq!(from_words("github:o/r", "R"), "github.com · o/r");
        assert_eq!(
            from_words("git+https://codeberg.org/o/r.git", "R"),
            "codeberg.org · o/r"
        );
        assert_eq!(app_id("PengVIn"), "flake-pengvin");
        assert_eq!(app_id("My App 2"), "flake-my-app-2");
    }
}
