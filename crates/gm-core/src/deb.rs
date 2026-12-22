// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading a `.deb`'s control file (as `dpkg-deb --field FILE` prints it)
//! and checking it before anything is installed (SCOPE-APPS.md, A8, A9).
//! Format: Debian Policy 5.1 (control file syntax) and 7.1 (relationship
//! fields).

/// What the Apps tab and gimbald need from the control file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Control {
    pub package: String,
    pub version: String,
    pub architecture: String,
    pub maintainer: String,
    /// The first line of `Description:`.
    pub summary: String,
    /// The rest of `Description:`, with Debian's " ." blank lines as empty
    /// lines.
    pub description: String,
    pub homepage: Option<String>,
    /// `Depends:` names: the first choice of each `a | b`, without versions
    /// or architecture qualifiers.
    pub depends: Vec<String>,
    pub installed_size_kib: Option<u64>,
}

/// Parses the control paragraph. Unknown fields are ignored.
pub fn parse_control(text: &str) -> Control {
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some((_, value)) = fields.last_mut() {
                value.push('\n');
                value.push_str(line.trim_start());
            }
        } else if let Some((name, value)) = line.split_once(':') {
            fields.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let get = |name: &str| {
        fields
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    let description = get("description").unwrap_or_default();
    let (summary, long) = description
        .split_once('\n')
        .unwrap_or((description.as_str(), ""));
    let long = long
        .lines()
        .map(|l| if l == "." { "" } else { l })
        .collect::<Vec<_>>()
        .join("\n");
    Control {
        package: get("package").unwrap_or_default(),
        version: get("version").unwrap_or_default(),
        architecture: get("architecture").unwrap_or_default(),
        maintainer: get("maintainer").unwrap_or_default(),
        summary: summary.trim().to_string(),
        description: long,
        homepage: get("homepage").filter(|h| !h.is_empty()),
        depends: get("depends").map(|d| depends(&d)).unwrap_or_default(),
        installed_size_kib: get("installed-size").and_then(|s| s.parse().ok()),
    }
}

/// `libgtk-3-0 (>= 3.0), libnss3 | libnss3-tools, libc6:amd64` ->
/// `["libgtk-3-0", "libnss3", "libc6"]`.
pub fn depends(field: &str) -> Vec<String> {
    field
        .split(',')
        .filter_map(|group| {
            let first = group.split('|').next()?.trim();
            let name = first
                .split(|c: char| c.is_whitespace() || c == '(' || c == '[')
                .next()?
                .split(':')
                .next()?
                .trim();
            (!name.is_empty()).then(|| name.to_string())
        })
        .collect()
}

/// Debian package names: lowercase letters, digits and `+ - .`, at least two
/// characters, starting with a letter or digit (Policy 5.6.1). Also what
/// makes the name safe as an id, a file name and a Nix attribute.
pub fn valid_package(name: &str) -> bool {
    name.len() >= 2
        && name.len() <= 100
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c))
}

/// Whether the `.deb` can be installed here, in plain words when not.
pub fn check(control: &Control) -> Result<(), String> {
    if !valid_package(&control.package) {
        return Err(
            "This file isn't a usable .deb package (its name is missing or invalid).".into(),
        );
    }
    if control.version.is_empty() || control.version.len() > 100 {
        return Err("This .deb has no usable version.".into());
    }
    match control.architecture.as_str() {
        "amd64" | "all" => Ok(()),
        "" => Err("This .deb doesn't say which computers it's for.".into()),
        other => Err(format!(
            "This .deb is for {other} computers. Gimbal OS here needs one for amd64 (64-bit PC)."
        )),
    }
}

/// The name the `.deb` gets in the Nix store: `<package>_<version>_<arch>.deb`
/// with anything a store path can't hold replaced by `-`. Nix store names
/// allow `A-Za-z0-9+-._?=` (Nix manual, "Store path"), may not start with
/// `.`, and are at most 211 bytes.
pub fn store_file_name(control: &Control) -> String {
    let raw = format!(
        "{}_{}_{}.deb",
        control.package, control.version, control.architecture
    );
    let mut name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "+-._?=".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    if name.starts_with('.') {
        name.insert(0, 'x');
    }
    if name.len() > 200 {
        name.truncate(196);
        name.push_str(".deb");
    }
    name
}

/// The maintainer scripts a `.deb` carries, from `dpkg-deb --info` output
/// (its list of control-archive members). Gimbal never runs them (A7); the
/// preview says so when there are any.
/// The paths in `dpkg-deb --contents` output (tar's long listing), without
/// the leading `./`, directories left out; a link's own path.
pub fn content_paths(listing: &str) -> Vec<String> {
    listing
        .lines()
        .filter(|l| !l.starts_with('d'))
        .filter_map(|l| {
            // mode owner size date time path [-> target]
            let path = l.split_whitespace().nth(5)?;
            let start = l.find(path)?;
            let rest = &l[start..];
            let path = rest.split(" -> ").next().unwrap_or(rest);
            let path = path.trim_start_matches("./").trim_end();
            (!path.is_empty()).then(|| path.to_string())
        })
        .collect()
}

/// The files in a `dpkg-deb --contents` listing whose mode has an `s` at
/// one of `at` (3: setuid, 6: setgid) and at none of `not`.
fn with_rights(listing: &str, at: usize, not: Option<usize>) -> Vec<String> {
    let has = |l: &str, i: usize| {
        l.split_whitespace()
            .next()
            .is_some_and(|m| m.len() >= 10 && matches!(m.as_bytes()[i], b's' | b'S'))
    };
    listing
        .lines()
        .filter(|l| !l.starts_with('d'))
        .zip(content_paths(listing))
        .filter(|(l, _)| has(l, at) && !not.is_some_and(|n| has(l, n)))
        .map(|(_, p)| p)
        .collect()
}

/// The files that run as their owner (setuid), without the leading `./`.
/// setuid.rs judges them, Electron's `chrome-sandbox` too.
pub fn setuid_paths(listing: &str) -> Vec<String> {
    with_rights(listing, 3, None)
}

/// The files that run with their group's rights only (setgid), without the
/// leading `./` (M50 C2), `chrome-sandbox` left out.
pub fn setgid_paths(listing: &str) -> Vec<String> {
    with_rights(listing, 6, Some(3))
        .into_iter()
        .filter(|p| !p.ends_with("chrome-sandbox"))
        .collect()
}

/// The lines of maintainer scripts that do something (comments and blank
/// lines left out), each with its script's name in front (M50 C2: read,
/// never run).
pub fn script_lines(scripts: &[(String, String)]) -> Vec<String> {
    scripts
        .iter()
        .flat_map(|(name, text)| {
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(move |l| format!("{name}: {l}"))
        })
        .take(2000)
        .collect()
}

#[cfg(test)]
mod setuid_tests {
    use super::*;

    #[test]
    fn setuid_and_setgid_files_are_found() {
        let listing = "drwxr-xr-x root/root 0 2026-01-01 00:00 ./opt/x/
                       -rwsr-xr-x root/root 10 2026-01-01 00:00 ./opt/x/chrome-sandbox
                       -rwxr-sr-x root/root 10 2026-01-01 00:00 ./usr/lib/x/helper
                       -rwxr-xr-x root/root 10 2026-01-01 00:00 ./usr/bin/x
";
        assert_eq!(setuid_paths(listing), ["opt/x/chrome-sandbox"]);
        assert_eq!(setgid_paths(listing), ["usr/lib/x/helper"]);
        let lines = script_lines(&[(
            "postinst".into(),
            "#!/bin/sh\n\nset -e\n# hi\nldconfig\n".replace("\\n", "\n"),
        )]);
        assert_eq!(lines, ["postinst: set -e", "postinst: ldconfig"]);
    }
}

/// A `.deb` that only adds a download source for apt (P5f, F1), like
/// Proton VPN's `protonvpn-stable-release`: every file is apt plumbing (a
/// sources or list file, a keyring, documentation) and there's at least one
/// source. Such a file has no app in it.
pub fn only_apt_source(paths: &[String]) -> bool {
    let plumbing = |p: &str| {
        p.starts_with("etc/apt/")
            || p.starts_with("usr/share/keyrings/")
            || p.starts_with("usr/share/doc/")
            || [".sources", ".list", ".gpg", ".asc"]
                .iter()
                .any(|e| p.ends_with(e))
    };
    let source = |p: &str| p.ends_with(".sources") || p.ends_with(".list");
    !paths.is_empty() && paths.iter().all(|p| plumbing(p)) && paths.iter().any(|p| source(p))
}

pub fn maintainer_scripts(info: &str) -> Vec<String> {
    const SCRIPTS: [&str; 5] = ["preinst", "postinst", "prerm", "postrm", "config"];
    let mut found: Vec<String> = info
        .lines()
        .filter_map(|l| {
            // " 1234 bytes,    20 lines   *  postinst             #!/bin/sh"
            l.split_whitespace()
                .find(|w| SCRIPTS.contains(w))
                .map(str::to_string)
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The app's name as the launcher shows it: the first plain `Name=` of a
/// `[Desktop Entry]` group in the `.deb`'s desktop files (given one after
/// another). `Name[de]=` and the names of actions (`[Desktop Action new]`)
/// are skipped. A `.deb`'s summary is often a sentence ("The web browser
/// from Brave"); this is "Brave Origin".
pub fn desktop_name(desktop_files: &str) -> Option<String> {
    let mut in_entry = false;
    for line in desktop_files.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some(name) = line.strip_prefix("Name=") {
            let name = name.trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real listings from the .deb test set (build VM, Dec 5).
    #[test]
    fn a_deb_that_only_adds_an_apt_source() {
        let proton = content_paths(include_str!(
            "../testdata/deb/protonvpn-stable-release-contents.txt"
        ));
        assert_eq!(proton.len(), 4, "{proton:?}");
        assert!(proton.contains(&"etc/apt/sources.list.d/protonvpn-stable.sources".to_string()));
        assert!(only_apt_source(&proton));
        let minecraft = content_paths(include_str!(
            "../testdata/deb/minecraft-launcher-contents.txt"
        ));
        assert!(minecraft.contains(&"usr/bin/minecraft-launcher".to_string()));
        assert!(!only_apt_source(&minecraft));
        // Docs alone, or a keyring with no source, isn't one.
        assert!(!only_apt_source(&["usr/share/doc/x/copyright".into()]));
        assert!(!only_apt_source(&["usr/share/keyrings/x.gpg".into()]));
        assert!(!only_apt_source(&[]));
        // A link keeps its own path.
        let link = content_paths(
            "lrwxrwxrwx root/root 0 2026-01-01 00:00 ./usr/bin/tool -> ../lib/tool/run\n",
        );
        assert_eq!(link, ["usr/bin/tool"]);
    }

    #[test]
    fn the_desktop_name_skips_translations_and_actions() {
        let text = "[Desktop Entry]\nName[de]=Brave Origin DE\nName=Brave Origin\n[Desktop Action new-window]\nName=New Window\n";
        assert_eq!(desktop_name(text).as_deref(), Some("Brave Origin"));
        let actions_first =
            "[Desktop Action x]\nName=New Window\n[Desktop Entry]\nType=Application\nName=App\n";
        assert_eq!(desktop_name(actions_first).as_deref(), Some("App"));
        assert_eq!(desktop_name(""), None);
        assert_eq!(desktop_name("[Desktop Entry]\nName=\n"), None);
    }

    const CLAUDE: &str = "Package: claude-desktop
Version: 6.28899.6
Architecture: amd64
Maintainer: Anthropic <support@anthropic.com>
Installed-Size: 512000
Depends: libgtk-3-0 (>= 3.24), libnss3, libasound2t64 | libasound2, libc6:amd64 (>= 2.17)
Homepage: https://claude.ai
Description: Claude for desktop
 Talk to Claude from your desktop.
 .
 Second paragraph.
";

    #[test]
    fn the_control_file_parses() {
        let c = parse_control(CLAUDE);
        assert_eq!(c.package, "claude-desktop");
        assert_eq!(c.version, "6.28899.6");
        assert_eq!(c.architecture, "amd64");
        assert_eq!(c.maintainer, "Anthropic <support@anthropic.com>");
        assert_eq!(c.summary, "Claude for desktop");
        assert_eq!(
            c.description,
            "Talk to Claude from your desktop.\n\nSecond paragraph."
        );
        assert_eq!(c.homepage.as_deref(), Some("https://claude.ai"));
        assert_eq!(
            c.depends,
            ["libgtk-3-0", "libnss3", "libasound2t64", "libc6"]
        );
        assert_eq!(c.installed_size_kib, Some(512000));
        assert!(check(&c).is_ok());
        assert_eq!(store_file_name(&c), "claude-desktop_6.28899.6_amd64.deb");
    }

    #[test]
    fn maintainer_scripts_are_found_in_the_info() {
        let info = " new Debian package, version 2.0.
 size 191718584 bytes: control archive=2346 bytes.
     397 bytes,    10 lines      control
    1200 bytes,    40 lines   *  postinst             #!/bin/sh
     300 bytes,    12 lines   *  postrm               #!/bin/sh
 Package: claude-desktop
";
        assert_eq!(maintainer_scripts(info), ["postinst", "postrm"]);
        assert!(maintainer_scripts(" 397 bytes, 10 lines control\n").is_empty());
    }

    #[test]
    fn bad_packages_are_refused_in_plain_words() {
        let arm = Control {
            architecture: "arm64".into(),
            ..parse_control(CLAUDE)
        };
        assert!(check(&arm).unwrap_err().contains("arm64"));
        let bad_name = Control {
            package: "../etc".into(),
            ..parse_control(CLAUDE)
        };
        assert!(check(&bad_name).is_err());
        assert!(check(&parse_control("")).is_err());
        assert!(!valid_package("A"));
        assert!(!valid_package("-x"));
        assert!(valid_package("g++-13"));
    }

    #[test]
    fn store_names_lose_what_a_store_path_cant_hold() {
        let c = Control {
            package: "zoom".into(),
            version: "6.2.5:1 beta~2".into(),
            architecture: "amd64".into(),
            ..Control::default()
        };
        assert_eq!(store_file_name(&c), "zoom_6.2.5-1-beta-2_amd64.deb");
        assert!(
            store_file_name(&Control {
                package: "x".repeat(250),
                ..c
            })
            .len()
                <= 200
        );
    }
}
