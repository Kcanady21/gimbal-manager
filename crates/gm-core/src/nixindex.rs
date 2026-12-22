// SPDX-License-Identifier: GPL-3.0-or-later
//! The NixOS-version check (SCOPE-APPS.md, A10): gimbal-nix's index of
//! `.deb` packages that nixpkgs also has, with each one's attribute,
//! version, description and whether it's unfree, read from Gimbal's own
//! pinned nixpkgs at build time. Installed at
//! `/run/current-system/sw/share/gimbal/nixpkgs-apps.json`; nothing is
//! looked up online.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::Deserialize;

/// Where gimbal-nix installs the index.
pub const PATH: &str = "/run/current-system/sw/share/gimbal/nixpkgs-apps.json";

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct Entry {
    /// The nixpkgs attribute path.
    pub attr: String,
    /// The app's name, for the screen.
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub unfree: bool,
    /// The vendor's own install updates itself (commands only), usually
    /// sooner than NixOS: the choice screen says so.
    #[serde(default, rename = "selfUpdating")]
    pub self_updating: bool,
    /// Commands only: the variables the vendor's script reads and the
    /// values this entry stands for when the command doesn't set them
    /// (Brave's `install.sh`: FLAVOR=browser, CHANNEL=release). The key may
    /// add `NAME=value` words after its link ("dl.brave.com/install.sh
    /// FLAVOR=origin"); a command matches when, for each variable here,
    /// its value (or this default) equals the key's (or this default).
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
    /// M41: the version on NixOS's rolling builds ("Most up to date"); empty
    /// when the index is older than M41 or the rolling branch lacks it.
    #[serde(default, rename = "latestVersion")]
    pub latest_version: String,
    /// The package's name (`lib.getName`): gimbald matches a failed build
    /// to an app by it (M41).
    #[serde(default)]
    pub pname: String,
    /// Commands only: the Linux the vendor's script expects (`ubuntu`): it
    /// installs with that system's package manager, so the choice screen
    /// says so and the sandbox shows it that Linux.
    #[serde(default)]
    pub distro: String,
}

impl Entry {
    /// Whether a command's variables are the ones this key stands for.
    fn vars_match(&self, key_vars: &[(&str, &str)], parsed: &crate::command::Parsed) -> bool {
        let wanted = |name: &str| {
            key_vars
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| *v)
                .or_else(|| self.vars.get(name).map(String::as_str))
        };
        let names = self
            .vars
            .keys()
            .map(String::as_str)
            .chain(key_vars.iter().map(|(n, _)| *n));
        for name in names {
            let given = parsed
                .var(name)
                .or_else(|| self.vars.get(name).map(String::as_str));
            if given != wanted(name) {
                return false;
            }
        }
        true
    }
}

/// A verified recipe (gimbal-nix `recipes/index.nix`, P6c1).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct Recipe {
    pub name: String,
    #[serde(default)]
    pub summary: String,
    /// What turning it on does, in plain words.
    #[serde(default)]
    pub changes: Vec<String>,
    /// Install links it stands for (normalized, like `commands` keys).
    #[serde(default)]
    pub links: Vec<String>,
    /// Debian package names it provides.
    #[serde(default)]
    pub packages: Vec<String>,
    /// Recorded lines it makes unnecessary (`translate`).
    #[serde(default)]
    pub covers: Vec<String>,
    /// The Linux to show its script in the sandbox: `ubuntu`.
    #[serde(default)]
    pub distro: String,
    /// The Flatpak of the same app: search shows the two as one app, the
    /// recipe as its NixOS kind.
    #[serde(default)]
    pub flathub: String,
    /// What the vendor's `.deb` lacks without the recipe (P5f, F2).
    #[serde(default, rename = "debNote")]
    pub deb_note: String,
    /// Like `covers`, but only in the recipe's own install script (the
    /// command is one of its links): lines too general to claim in other
    /// scripts (P6d, C3).
    #[serde(default, rename = "ownCovers")]
    pub own_covers: Vec<String>,
    /// M41: the nixpkgs attribute the recipe's module installs, for recipes
    /// whose version the person chooses; empty for the rest.
    #[serde(default)]
    pub package: String,
    /// Its version in Gimbal OS's nixpkgs and on the rolling builds, and its
    /// `pname`, when `package` is set.
    #[serde(default)]
    pub version: String,
    #[serde(default, rename = "latestVersion")]
    pub latest_version: String,
    #[serde(default)]
    pub pname: String,
}

/// A Debian package name Gimbal can translate (gimbal-nix
/// `lib/deb-programs.nix` and `lib/deb-depends.nix`, P6c2).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct PackageVersion {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct DebPackage {
    /// `program` (installed on the system), `library` (for nix-ld), or
    /// `base` (every Gimbal OS has it).
    pub kind: String,
    /// The nixpkgs packages it becomes, with versions (`git-2.51.0`).
    #[serde(default)]
    pub provides: Vec<String>,
    /// M45 F4: each package's name and version, without splitting `provides`
    /// (an older index may omit it).
    #[serde(default)]
    pub packages: Vec<PackageVersion>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct Index {
    #[serde(default)]
    pub version: u32,
    /// `.deb` package name -> the nixpkgs app.
    #[serde(default)]
    pub apps: BTreeMap<String, Entry>,
    /// Install-command link (normalized, `command::normalize`) -> the
    /// nixpkgs app (P6a).
    #[serde(default)]
    pub commands: BTreeMap<String, Entry>,
    /// Recipe id -> the recipe (P6c1).
    #[serde(default)]
    pub recipes: BTreeMap<String, Recipe>,
    /// Debian package name -> what it becomes (P6c2).
    #[serde(default, rename = "debPackages")]
    pub deb_packages: BTreeMap<String, DebPackage>,
    /// AppImage desktop id, or lowercased app name -> the nixpkgs app
    /// (P5a, B7; gimbal-nix `lib/appimage-nixpkgs.nix`).
    #[serde(default)]
    pub appimages: BTreeMap<String, Entry>,
    /// Tar app keys -> nixpkgs package, recipe, or built-in Gimbal app
    /// (M52, T1; gimbal-nix `lib/tar-nixpkgs.nix`).
    #[serde(default)]
    pub tars: BTreeMap<String, TarEntry>,
    /// Flatpak app id -> the nixpkgs app (P5b, F12; gimbal-nix
    /// `lib/flathub-nixpkgs.nix`).
    #[serde(default)]
    pub flathub: BTreeMap<String, Entry>,
    /// nixpkgs attributes that need system setup through their NixOS
    /// module: never installed as a plain package (P5b).
    #[serde(default, rename = "needsSetup")]
    pub needs_setup: Vec<String>,
    /// Where imported `.deb`s are checked for updates, by `Package:` name
    /// (gimbal-nix `lib/deb-updates.nix`, P5d).
    #[serde(default, rename = "debUpdates")]
    pub deb_updates: BTreeMap<String, crate::deb_update::SourceEntry>,
    /// Apps that run through the apt bridge (M30; gimbal-nix
    /// `lib/apt-bridge.nix`), by `.deb` package name.
    #[serde(default, rename = "aptBridge")]
    pub apt_bridge: crate::aptbridge::List,
    /// NixOS apps that never offer a choice of version (M41): R (D18).
    #[serde(default, rename = "noChoice")]
    pub no_choice: Vec<String>,
    /// M45: the locked revisions of the package sets this index's versions
    /// came from (`nixpkgs`, `nixpkgs-unstable`, `nixpkgs-docker`,
    /// `nixpkgs-tailscale`, `nixpkgs-r`). A per-app check for a pinned
    /// app uses the newest Gimbal OS's index and its inputs.
    #[serde(default)]
    pub inputs: BTreeMap<String, crate::pinned::Source>,
    /// M48 B1: a program's name -> the nixpkgs attribute that has it, where
    /// they differ or aren't found by searching (`glslangValidator` ->
    /// `glslang`; gimbal-nix `lib/program-packages.nix`).
    #[serde(default)]
    pub programs: BTreeMap<String, String>,
}

/// One entry in `nixpkgs-apps.json`'s `tars` map (M52 T1): a NixOS package
/// (`attr`), a verified recipe (`recipe`), or a built-in Gimbal package
/// (`builtin`, such as `"zen"`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct TarEntry {
    #[serde(default)]
    pub attr: String,
    #[serde(default)]
    pub recipe: String,
    #[serde(default)]
    pub builtin: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    #[serde(default, rename = "latestVersion")]
    pub latest_version: String,
    #[serde(default)]
    pub unfree: bool,
    #[serde(default)]
    pub pname: String,
}

impl Index {
    /// The index's text; an unreadable or missing index is empty (the check
    /// is then skipped, never an error).
    pub fn parse(text: Option<&str>) -> Index {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    /// The nixpkgs app for an AppImage: by its desktop id, else by its name
    /// lowercased.
    pub fn for_appimage(&self, id: &str, name: &str) -> Option<&Entry> {
        self.appimages
            .get(id)
            .or_else(|| self.appimages.get(&name.to_lowercase()))
    }

    /// The NixOS/recipe/built-in alternative for a tar app (M52 T1), trying
    /// `keys` in order (each lowercased).
    pub fn for_tar(&self, keys: &[String]) -> Option<&TarEntry> {
        keys.iter()
            .find_map(|k| self.tars.get(&k.to_ascii_lowercase()))
    }

    /// The nixpkgs app for a `.deb` package name.
    pub fn for_deb(&self, package: &str) -> Option<&Entry> {
        self.apps.get(package)
    }

    /// The recipe that provides a `.deb`'s `Package:` (P5f, F2), by id.
    pub fn recipe_for_deb(&self, package: &str) -> Option<(&str, &Recipe)> {
        self.recipes
            .iter()
            .find(|(_, r)| r.packages.iter().any(|p| p == package))
            .map(|(id, r)| (id.as_str(), r))
    }

    /// The entry with this attribute (gimbald accepts only these).
    pub fn by_attr(&self, attr: &str) -> Option<&Entry> {
        self.apps
            .values()
            .chain(self.commands.values())
            .chain(self.appimages.values())
            .chain(self.flathub.values())
            .find(|e| e.attr == attr)
    }

    /// Whether `attr` is allowed by any hand list, including `tars`.
    pub fn has_attr(&self, attr: &str) -> bool {
        self.by_attr(attr).is_some()
            || self
                .tars
                .values()
                .any(|t| !t.attr.is_empty() && t.attr == attr)
    }

    /// The recipe a pasted command's link stands for (`get.docker.com`):
    /// the recipe's id and the recipe. The longest matching link wins.
    pub fn recipe_for_command(&self, text: &str) -> Option<(&str, &Recipe)> {
        crate::command::parse(text).urls.iter().find_map(|url| {
            let normalized = crate::command::normalize(url);
            self.recipes
                .iter()
                .flat_map(|(id, r)| r.links.iter().map(move |l| (l, id, r)))
                .filter(|(link, _, _)| crate::command::matches_key(&normalized, link))
                .max_by_key(|(link, _, _)| link.len())
                .map(|(_, id, r)| (id.as_str(), r))
        })
    }

    /// The known installer behind a pasted command: the first of its links
    /// that falls under an index key whose variables match (`Entry::vars`;
    /// the longest key wins). Returns the key and the app.
    pub fn for_command(&self, text: &str) -> Option<(&str, &Entry)> {
        let parsed = crate::command::parse(text);
        parsed.urls.iter().find_map(|url| {
            let normalized = crate::command::normalize(url);
            self.commands
                .iter()
                .filter(|(key, entry)| {
                    let mut words = key.split_whitespace();
                    let link = words.next().unwrap_or_default();
                    let key_vars: Vec<(&str, &str)> =
                        words.filter_map(|w| w.split_once('=')).collect();
                    crate::command::matches_key(&normalized, link)
                        && entry.vars_match(&key_vars, &parsed)
                })
                .max_by_key(|(key, _)| key.len())
                .map(|(key, entry)| (key.as_str(), entry))
        })
    }
}

/// The leading run of dotted numbers in a version, after a Debian epoch
/// (`1:`): `1:1.96.0-1700000` -> [1, 96, 0].
fn numbers(version: &str) -> Vec<u64> {
    let v = version
        .split_once(':')
        .map_or(version, |(epoch, rest)| {
            if epoch.chars().all(|c| c.is_ascii_digit()) {
                rest
            } else {
                version
            }
        })
        .trim_start_matches(['v', 'V']);
    let mut out = Vec::new();
    for part in v.split('.') {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            break;
        }
        out.push(digits.parse().unwrap_or(0));
        if digits.len() != part.len() {
            break;
        }
    }
    out
}

/// Compares two versions by their leading dotted numbers; `None` when
/// either has none.
pub fn compare(a: &str, b: &str) -> Option<Ordering> {
    let (x, y) = (numbers(a), numbers(b));
    if x.is_empty() || y.is_empty() {
        return None;
    }
    let n = x.len().max(y.len());
    let pad = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
    Some(
        (0..n)
            .map(|i| pad(&x, i).cmp(&pad(&y, i)))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal),
    )
}

/// The line under the two choices.
pub fn comparison_line(deb_version: &str, nix_version: &str) -> &'static str {
    match compare(deb_version, nix_version) {
        Some(Ordering::Greater) => "The .deb is newer.",
        Some(_) => "The NixOS version is as new or newer.",
        None => "Can't compare the versions.",
    }
}

/// The same line for a tar archive's preview (M52, T1).
pub fn tar_comparison_line(tar_version: &str, other_version: &str, other_label: &str) -> String {
    match compare(tar_version, other_version) {
        Some(Ordering::Greater) => "The tar file is newer.".into(),
        Some(_) => format!("The {other_label} version is as new or newer."),
        None => "Can't compare the versions.".into(),
    }
}

/// The same line for an AppImage's preview (P5a, B7).
pub fn appimage_comparison_line(appimage_version: &str, nix_version: &str) -> &'static str {
    match compare(appimage_version, nix_version) {
        Some(Ordering::Greater) => "The AppImage is newer.",
        Some(_) => "The NixOS version is as new or newer.",
        None => "Can't compare the versions.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_is_found_by_the_debian_package_it_provides() {
        let index = Index::parse(Some(
            r#"{"version":1,"apps":{},"recipes":{
              "mullvad-vpn":{"name":"Mullvad VPN","packages":["mullvad-vpn"],"debNote":"Needs its service."},
              "steam":{"name":"Steam","packages":["steam-launcher","steam"]}}}"#,
        ));
        let (id, r) = index.recipe_for_deb("steam-launcher").unwrap();
        assert_eq!((id, r.name.as_str()), ("steam", "Steam"));
        assert_eq!(r.deb_note, "");
        let (id, r) = index.recipe_for_deb("mullvad-vpn").unwrap();
        assert_eq!(
            (id, r.deb_note.as_str()),
            ("mullvad-vpn", "Needs its service.")
        );
        assert!(index.recipe_for_deb("slack-desktop").is_none());
    }

    #[test]
    fn appimages_match_by_desktop_id_then_name() {
        let index = Index::parse(Some(
            r#"{"version":1,"appimages":{
                "md.obsidian.Obsidian":{"attr":"obsidian","name":"Obsidian","version":"1.8.9","unfree":true},
                "localsend":{"attr":"localsend","name":"LocalSend","version":"1.17.0"}}}"#,
        ));
        assert_eq!(
            index
                .for_appimage("md.obsidian.Obsidian", "Whatever")
                .map(|e| e.attr.as_str()),
            Some("obsidian")
        );
        assert_eq!(
            index
                .for_appimage("org.localsend.localsend_app", "LocalSend")
                .map(|e| e.attr.as_str()),
            Some("localsend")
        );
        assert_eq!(index.for_appimage("x", "Unknown"), None);
        assert_eq!(
            appimage_comparison_line("1.19.0", "1.18.0"),
            "The AppImage is newer."
        );
        assert_eq!(
            appimage_comparison_line("1.18.0", "1.18.0"),
            "The NixOS version is as new or newer."
        );
        // gimbald's InstallNixpkgs accepts these attributes too.
        assert_eq!(
            index.by_attr("localsend").map(|e| e.name.as_str()),
            Some("LocalSend")
        );
    }

    const INDEX: &str = r#"{
      "version": 1,
      "apps": {
        "code": { "attr": "vscode", "name": "Visual Studio Code", "version": "1.95.3",
                  "description": "Code editor", "unfree": true },
        "signal-desktop": { "attr": "signal-desktop", "name": "Signal", "version": "7.30.0" }
      }
    }"#;

    #[test]
    fn the_index_finds_by_deb_name_and_attribute() {
        let index = Index::parse(Some(INDEX));
        assert_eq!(index.for_deb("code").unwrap().attr, "vscode");
        assert!(index.for_deb("code").unwrap().unfree);
        assert!(!index.for_deb("signal-desktop").unwrap().unfree);
        assert_eq!(index.by_attr("vscode").unwrap().name, "Visual Studio Code");
        assert!(index.for_deb("claude-desktop").is_none());
        assert!(index.by_attr("hello").is_none());
        assert_eq!(Index::parse(None), Index::default());
        let with_commands = Index::parse(Some(
            r#"{"version":1,"apps":{},"commands":{
              "claude.ai/install.sh":{"attr":"claude-code","name":"Claude Code","version":"2.1.331","unfree":true,"selfUpdating":true},
              "astral.sh/uv":{"attr":"uv","name":"uv","version":"0.13.9"},
              "astral.sh/uv/old":{"attr":"uv-old","name":"old uv","version":"0.1"}}}"#,
        ));
        let (key, e) = with_commands
            .for_command("curl -fsSL https://claude.ai/install.sh | bash")
            .unwrap();
        assert_eq!(
            (key, e.attr.as_str(), e.self_updating),
            ("claude.ai/install.sh", "claude-code", true)
        );
        assert_eq!(
            with_commands
                .for_command("https://astral.sh/uv/install.sh")
                .unwrap()
                .1
                .attr,
            "uv"
        );
        assert_eq!(
            with_commands
                .for_command("https://astral.sh/uv/old/x.sh")
                .unwrap()
                .0,
            "astral.sh/uv/old",
            "the longest key wins"
        );
        assert!(
            with_commands
                .for_command("curl https://example.com/i.sh | sh")
                .is_none()
        );
        assert_eq!(
            with_commands.by_attr("claude-code").unwrap().name,
            "Claude Code"
        );
        assert_eq!(Index::parse(Some("{")), Index::default());
    }

    #[test]
    fn brave_s_one_script_is_two_apps_by_its_variables() {
        let index = Index::parse(Some(
            r#"{"version":1,"apps":{},"commands":{
              "dl.brave.com/install.sh":{"attr":"brave","name":"Brave","version":"1.100.59","vars":{"FLAVOR":"browser","CHANNEL":"release"},"distro":"ubuntu"},
              "dl.brave.com/install.sh FLAVOR=origin":{"attr":"brave-origin","name":"Brave Origin","version":"1.100.59","vars":{"FLAVOR":"browser","CHANNEL":"release"},"distro":"ubuntu"}}}"#,
        ));
        let attr = |cmd: &str| index.for_command(cmd).map(|(_, e)| e.attr.clone());
        assert_eq!(
            attr("curl -fsS https://dl.brave.com/install.sh | FLAVOR=origin sh").as_deref(),
            Some("brave-origin")
        );
        assert_eq!(
            index
                .for_command("curl -fsS https://dl.brave.com/install.sh | FLAVOR=origin sh")
                .unwrap()
                .0,
            "dl.brave.com/install.sh FLAVOR=origin"
        );
        assert_eq!(
            attr("curl -fsS https://dl.brave.com/install.sh | sh").as_deref(),
            Some("brave")
        );
        assert_eq!(
            attr("curl -fsS https://dl.brave.com/install.sh | FLAVOR=browser CHANNEL=release sh")
                .as_deref(),
            Some("brave")
        );
        // NixOS has only the release channel: beta and nightly aren't it.
        assert_eq!(
            attr("curl -fsS https://dl.brave.com/install.sh | FLAVOR=origin CHANNEL=beta sh"),
            None
        );
        assert_eq!(
            attr("curl -fsS https://dl.brave.com/install.sh | CHANNEL=nightly sh"),
            None
        );
        // The link alone is the default: Brave.
        assert_eq!(
            attr("https://dl.brave.com/install.sh").as_deref(),
            Some("brave")
        );
        assert_eq!(
            index
                .for_command("https://dl.brave.com/install.sh")
                .unwrap()
                .1
                .distro,
            "ubuntu"
        );
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert_eq!(compare("1.96.0-1700000", "1.95.3"), Some(Ordering::Greater));
        assert_eq!(compare("1:7.30.0", "7.30"), Some(Ordering::Equal));
        assert_eq!(compare("6.2", "6.10"), Some(Ordering::Less));
        assert_eq!(compare("v2.0.1", "2.0.0"), Some(Ordering::Greater));
        assert_eq!(compare("2024.05~beta", "2024.4"), Some(Ordering::Greater));
        assert_eq!(compare("latest", "1.0"), None);
        assert_eq!(comparison_line("1.96.0", "1.95.3"), "The .deb is newer.");
        assert_eq!(
            comparison_line("1.95.3", "1.95.3"),
            "The NixOS version is as new or newer."
        );
        assert_eq!(
            comparison_line("nightly", "1.0"),
            "Can't compare the versions."
        );
    }
}
