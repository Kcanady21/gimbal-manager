// SPDX-License-Identifier: GPL-3.0-or-later
//! `apps.json`: the apps a user installed through Gimbal Manager, beside the
//! machine's `configuration.nix` (SCOPE-APPS.md, A4). gimbald writes it;
//! gimbal-nix reads it (`builtins.fromJSON`) and builds each app; the Apps
//! tab reads it to show the list. Architecture section 3: GUIs write data,
//! Nix reads it, and the file has a schema version.

use serde::{Deserialize, Serialize};

/// The schema this code reads and writes.
pub const SCHEMA: u32 = 1;

/// The file name, next to `configuration.nix`.
pub const FILE_NAME: &str = "apps.json";

/// How an imported `.deb` is made to run on NixOS (SCOPE-APPS.md, A6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Programs patched (autoPatchelf) to find their libraries in nixpkgs.
    #[default]
    Patch,
    /// Run inside an FHS environment with a broad library set.
    Fhs,
}

/// Which NixOS build an app comes from (M41, D19): "Most up to date"
/// (NixOS's rolling builds) or "Stable" (Gimbal OS's own nixpkgs). In
/// `apps.json` as `"channel": "latest" | "stable"`; an entry without one is
/// stable (decision 6), so nothing moves under anyone after M41.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Latest,
    #[default]
    Stable,
}

impl Channel {
    /// The word in `apps.json`, gimbald's calls and the terminal.
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Latest => "latest",
            Channel::Stable => "stable",
        }
    }

    pub fn parse(text: &str) -> Option<Channel> {
        match text {
            "latest" => Some(Channel::Latest),
            "stable" => Some(Channel::Stable),
            _ => None,
        }
    }
}

/// One app imported from a `.deb`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebApp {
    /// The `.deb`'s `Package:` name; also the app's id here.
    pub id: String,
    pub version: String,
    /// `Maintainer:`, shown as the publisher.
    pub maintainer: String,
    /// The first line of `Description:`.
    pub summary: String,
    /// The store file name: what `requireFile` looks for.
    pub file: String,
    /// SHA-256 of the `.deb`, hex.
    pub sha256: String,
    pub size: u64,
    /// Where it came from, when known (for updates and a new machine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `Depends:` package names (first of each alternative).
    #[serde(default)]
    pub depends: Vec<String>,
    #[serde(default)]
    pub mode: Mode,
    /// The user chose `mode` ("Try compatibility mode" or "Back to normal
    /// mode", P5f F4): an update keeps it instead of starting from patch
    /// mode.
    #[serde(
        default,
        rename = "modeChosen",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub mode_chosen: bool,
    /// The app that installs and updates this `.deb` through Gimbal's apt
    /// bridge (M30): its id in gimbal-nix's bridge list, such as
    /// `artcraft-launcher`. Gimbal's weekly notification leaves it out; the
    /// Library says who updates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

/// One app installed from nixpkgs instead of its `.deb` (SCOPE-APPS.md,
/// A10). Only attributes in gimbal-nix's index (`nixindex`) are accepted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NixApp {
    /// The nixpkgs attribute path, for example `vscode`; also the app's id.
    pub attr: String,
    /// The app's name, for the list.
    pub name: String,
    /// The version when it was chosen (the installed one follows Gimbal OS).
    #[serde(default)]
    pub version: String,
    /// The `.deb` package name it was chosen instead of.
    #[serde(default)]
    pub instead_of: String,
    /// From search (P5b, F14): not open source, so gimbal-nix allows it by
    /// `pname` (recorded by gimbald from the package list).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unfree: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pname: String,
    /// M41: most up to date or stable; `None` (no field) is stable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<Channel>,
}

impl NixApp {
    /// The app's version track: stable when the entry has none (M41).
    pub fn track(&self) -> Channel {
        self.channel.unwrap_or_default()
    }
}

/// A verified recipe (SCOPE-APPS.md, P6c1): system setup that gimbal-nix's
/// `recipes/<id>.nix` describes, turned on for these users.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeApp {
    /// The recipe's id in gimbal-nix's `recipes/index.nix`.
    pub id: String,
    pub name: String,
    /// The accounts that set it up; the entry goes once none is left.
    pub users: Vec<String>,
    /// The install link or command it was chosen for.
    #[serde(default)]
    pub instead_of: String,
    /// M41: for recipes whose module takes a package; `None` is stable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<Channel>,
}

impl RecipeApp {
    pub fn track(&self) -> Channel {
        self.channel.unwrap_or_default()
    }
}

/// What an install command's `apt-get install` lines became (P6c2), by
/// Debian package name; gimbal-nix turns them into nixpkgs programs and
/// nix-ld libraries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslatedApp {
    /// `command-<app>`, so it never clashes with a `.deb` or attribute.
    pub id: String,
    pub name: String,
    /// The install link it was translated from.
    #[serde(default)]
    pub instead_of: String,
    pub debs: Vec<String>,
    /// nixpkgs attributes the assistant picked (P6c3), checked by gimbald:
    /// programs installed on the system...
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<String>,
    /// ...and packages whose libraries go to nix-ld.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<String>,
}

/// One app imported from an AppImage (P5a-appimages.md). Stored like a
/// `.deb` (B3): the file in the Nix store under `file`, with a GC root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppImageApp {
    /// The top-level desktop file's name without `.desktop`, made safe
    /// (`gm_core::appimage::meta`); also the app's id.
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    #[serde(default)]
    pub summary: String,
    /// The store file name: what the build looks for.
    pub file: String,
    /// SHA-256 of the AppImage, hex.
    pub sha256: String,
    pub size: u64,
    /// Where it was downloaded from, when known (B9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The runtime's `.upd_info` text, if any (part 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_info: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Apps {
    pub version: u32,
    #[serde(default)]
    pub debs: Vec<DebApp>,
    /// Added in schema 1 without a bump: older files simply have none.
    #[serde(default)]
    pub nixpkgs: Vec<NixApp>,
    /// Verified recipes (P6c1); also added in schema 1.
    #[serde(default)]
    pub recipes: Vec<RecipeApp>,
    /// Translated install-command packages (P6c2); also schema 1.
    #[serde(default)]
    pub translated: Vec<TranslatedApp>,
    /// Imported AppImages (P5a); also schema 1. An older Gimbal Manager
    /// rewriting the file would drop this list; that's accepted, as for the
    /// earlier additions, because gimbald and Gimbal Manager ship together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub appimages: Vec<AppImageApp>,
    /// Apps built from a project's own flake (M49); also schema 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flakes: Vec<FlakeApp>,
    /// Apps imported from tar archives (M52); also schema 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tars: Vec<TarApp>,
}

/// One app imported from a tar archive (M52-apps-from-a-tar.md). Stored like
/// a `.deb` and an AppImage (T4): the archive is in the Nix store under `file`
/// with a GC root, and gimbald never opens it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TarApp {
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    #[serde(default)]
    pub summary: String,
    /// The store file name: what the Nix build looks for.
    pub file: String,
    /// SHA-256 of the tar file, hex.
    pub sha256: String,
    pub size: u64,
    /// Where it was downloaded from, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `"patch"` or `"fhs"` (retries with `"fhs"` when patch mode fails).
    #[serde(default)]
    pub mode: Mode,
    /// Relative path to the program to start, inside the unwrapped archive.
    pub program: String,
    /// Menu entry metadata; `None` for command-only installs with the menu switch off (T7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<TarMenu>,
}

/// Menu entry and icon location for a tar app (M52 Part B).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TarMenu {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Filename under `share/applications/` (e.g. `antigravity-app.desktop`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub desktop_name: String,
    /// Relative path to a shipped `.desktop` file inside the tar, if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub desktop: String,
    /// Relative path to the icon file (in the tar, or inside `icon_asar`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Relative path to an Electron `.asar` archive holding `icon`, if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon_asar: String,
    /// Whether this is an Electron app (Wayland Ozone env defaults).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub electron: bool,
}

/// One app built from a project's own flake (M49, C3): where it is, the
/// exact commit, the package, and a menu entry Gimbal makes when the
/// package has none. gimbald checks every field (`flake::url_ok`, …);
/// gimbal-nix builds `packages.<system>.<attr>` of the locked flake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlakeApp {
    /// `flake-<name>` (`flake::app_id`).
    pub id: String,
    pub name: String,
    /// `github:o/r`, `gitlab:o/r`, `sourcehut:~o/r` or `git+https://…`.
    pub url: String,
    /// The branch it follows (D4); empty for the repo's default.
    #[serde(default, rename = "ref", skip_serializing_if = "String::is_empty")]
    pub r#ref: String,
    /// The commit installed: 40 hex digits.
    pub rev: String,
    /// Its tree's hash as Nix reported it (`sha256-…`), kept as a record.
    pub nar_hash: String,
    /// The commit's time (seconds since 1970), for telling a newer commit
    /// from a rewritten history (D1).
    #[serde(default)]
    pub last_modified: u64,
    /// The package: `packages.<system>.<attr>`.
    pub attr: String,
    /// A menu entry when the package has none (C2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<FlakeMenu>,
    /// The link or command it was installed from.
    #[serde(default)]
    pub instead_of: String,
}

/// The menu entry gimbal-nix makes for a flake app (C2): data, never a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakeMenu {
    pub name: String,
    /// A program in the package's `bin/`.
    pub program: String,
    /// Plain words after it (`gui`).
    #[serde(default)]
    pub args: Vec<String>,
    /// An icon name the package installs under `share/icons`, or empty.
    #[serde(default)]
    pub icon: String,
}

impl FlakeApp {
    /// The commit, short, as its version.
    pub fn version(&self) -> String {
        self.rev.chars().take(7).collect()
    }
}

impl Default for Apps {
    fn default() -> Self {
        Apps {
            version: SCHEMA,
            debs: Vec::new(),
            nixpkgs: Vec::new(),
            recipes: Vec::new(),
            translated: Vec::new(),
            appimages: Vec::new(),
            flakes: Vec::new(),
            tars: Vec::new(),
        }
    }
}

impl Apps {
    /// Reads the file's text. A missing file is an empty list; a newer
    /// schema than this code knows is an error, so nothing is lost by
    /// rewriting it.
    pub fn parse(text: Option<&str>) -> Result<Apps, String> {
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            return Ok(Apps::default());
        };
        let apps: Apps =
            serde_json::from_str(text).map_err(|e| format!("apps.json is unreadable: {e}"))?;
        if apps.version > SCHEMA {
            return Err(format!(
                "apps.json uses schema {}, newer than this Gimbal Manager ({SCHEMA}). Update Gimbal OS first.",
                apps.version
            ));
        }
        Ok(apps)
    }

    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("apps serialize");
        text.push('\n');
        text
    }

    pub fn deb(&self, id: &str) -> Option<&DebApp> {
        self.debs.iter().find(|d| d.id == id)
    }

    /// Adds or replaces (an update) the app with this id, keeping the list
    /// sorted by id so the file diffs cleanly. Returns the replaced one.
    pub fn upsert(&mut self, app: DebApp) -> Option<DebApp> {
        let old = self
            .debs
            .iter()
            .position(|d| d.id == app.id)
            .map(|i| self.debs.remove(i));
        self.debs.push(app);
        self.debs.sort_by(|a, b| a.id.cmp(&b.id));
        old
    }

    pub fn remove(&mut self, id: &str) -> Option<DebApp> {
        let i = self.debs.iter().position(|d| d.id == id)?;
        Some(self.debs.remove(i))
    }

    pub fn nix(&self, attr: &str) -> Option<&NixApp> {
        self.nixpkgs.iter().find(|n| n.attr == attr)
    }

    /// Adds or replaces the nixpkgs app with this attribute, sorted.
    pub fn upsert_nix(&mut self, app: NixApp) -> Option<NixApp> {
        let old = self
            .nixpkgs
            .iter()
            .position(|n| n.attr == app.attr)
            .map(|i| self.nixpkgs.remove(i));
        self.nixpkgs.push(app);
        self.nixpkgs.sort_by(|a, b| a.attr.cmp(&b.attr));
        old
    }

    pub fn remove_nix(&mut self, attr: &str) -> Option<NixApp> {
        let i = self.nixpkgs.iter().position(|n| n.attr == attr)?;
        Some(self.nixpkgs.remove(i))
    }

    pub fn recipe(&self, id: &str) -> Option<&RecipeApp> {
        self.recipes.iter().find(|r| r.id == id)
    }

    /// Turns a recipe on for a user (adding the entry if needed), sorted.
    pub fn add_recipe_user(&mut self, id: &str, name: &str, user: &str, instead_of: &str) {
        match self.recipes.iter_mut().find(|r| r.id == id) {
            Some(r) => {
                if !r.users.iter().any(|u| u == user) {
                    r.users.push(user.to_string());
                }
            }
            None => {
                self.recipes.push(RecipeApp {
                    id: id.to_string(),
                    name: name.to_string(),
                    users: vec![user.to_string()],
                    instead_of: instead_of.to_string(),
                    channel: None,
                });
                self.recipes.sort_by(|a, b| a.id.cmp(&b.id));
            }
        }
    }

    /// M41: sets a NixOS app's or recipe's version track. False when
    /// neither list has `id`.
    pub fn set_channel(&mut self, id: &str, channel: Channel) -> bool {
        if let Some(n) = self.nixpkgs.iter_mut().find(|n| n.attr == id) {
            n.channel = Some(channel);
            true
        } else if let Some(r) = self.recipes.iter_mut().find(|r| r.id == id) {
            r.channel = Some(channel);
            true
        } else {
            false
        }
    }

    /// M41: the version track of the NixOS app or recipe `id`.
    pub fn channel_of(&self, id: &str) -> Option<Channel> {
        self.nix(id)
            .map(NixApp::track)
            .or_else(|| self.recipe(id).map(RecipeApp::track))
    }

    pub fn translated(&self, id: &str) -> Option<&TranslatedApp> {
        self.translated.iter().find(|t| t.id == id)
    }

    /// Adds an install command's packages, merged with any it had, sorted.
    pub fn upsert_translated(&mut self, app: TranslatedApp) {
        match self.translated.iter_mut().find(|t| t.id == app.id) {
            Some(old) => {
                for (from, into) in [
                    (app.debs, &mut old.debs),
                    (app.packages, &mut old.packages),
                    (app.libraries, &mut old.libraries),
                ] {
                    for d in from {
                        if !into.contains(&d) {
                            into.push(d);
                        }
                    }
                    into.sort();
                }
            }
            None => {
                let mut app = app;
                for list in [&mut app.debs, &mut app.packages, &mut app.libraries] {
                    list.sort();
                    list.dedup();
                }
                self.translated.push(app);
                self.translated.sort_by(|a, b| a.id.cmp(&b.id));
            }
        }
    }

    pub fn appimage(&self, id: &str) -> Option<&AppImageApp> {
        self.appimages.iter().find(|a| a.id == id)
    }

    /// Adds or replaces (an update) the AppImage with this id, sorted.
    pub fn upsert_appimage(&mut self, app: AppImageApp) -> Option<AppImageApp> {
        let old = self
            .appimages
            .iter()
            .position(|a| a.id == app.id)
            .map(|i| self.appimages.remove(i));
        self.appimages.push(app);
        self.appimages.sort_by(|a, b| a.id.cmp(&b.id));
        old
    }

    pub fn remove_appimage(&mut self, id: &str) -> Option<AppImageApp> {
        let i = self.appimages.iter().position(|a| a.id == id)?;
        Some(self.appimages.remove(i))
    }

    /// `Remove(id)` looks an id up in every list, so an AppImage may not
    /// take an id another kind of app has: the message says what has it.
    pub fn appimage_id_clash(&self, id: &str, name: &str) -> Option<String> {
        if self.deb(id).is_some() {
            Some(format!(
                "“{name}” is already installed from a .deb. Remove it first."
            ))
        } else if self.tar(id).is_some()
            || self.nix(id).is_some()
            || self.translated(id).is_some()
            || self.recipe(id).is_some()
            || self.flake(id).is_some()
        {
            Some(format!(
                "Another app called “{id}” is already installed. Remove it first."
            ))
        } else {
            None
        }
    }

    pub fn tar(&self, id: &str) -> Option<&TarApp> {
        self.tars.iter().find(|t| t.id == id)
    }

    /// Adds or replaces (an update) the tar app with this id, sorted.
    pub fn upsert_tar(&mut self, app: TarApp) -> Option<TarApp> {
        let old = self
            .tars
            .iter()
            .position(|t| t.id == app.id)
            .map(|i| self.tars.remove(i));
        self.tars.push(app);
        self.tars.sort_by(|a, b| a.id.cmp(&b.id));
        old
    }

    pub fn remove_tar(&mut self, id: &str) -> Option<TarApp> {
        let i = self.tars.iter().position(|t| t.id == id)?;
        Some(self.tars.remove(i))
    }

    /// `Remove(id)` looks an id up in every list, so a tar app may not take
    /// an id another kind of app has.
    pub fn tar_id_clash(&self, id: &str, name: &str) -> Option<String> {
        if self.deb(id).is_some() {
            Some(format!(
                "“{name}” is already installed from a .deb. Remove it first."
            ))
        } else if self.appimage(id).is_some() {
            Some(format!(
                "“{name}” is already installed from an AppImage. Remove it first."
            ))
        } else if self.nix(id).is_some()
            || self.translated(id).is_some()
            || self.recipe(id).is_some()
            || self.flake(id).is_some()
        {
            Some(format!(
                "Another app called “{id}” is already installed. Remove it first."
            ))
        } else {
            None
        }
    }

    pub fn remove_translated(&mut self, id: &str) -> Option<TranslatedApp> {
        let i = self.translated.iter().position(|t| t.id == id)?;
        Some(self.translated.remove(i))
    }

    /// Takes a user off a recipe; the entry goes with its last user.
    /// Returns the recipe as it was, or `None` when that user didn't have it.
    /// A flake app by id (M49).
    pub fn flake(&self, id: &str) -> Option<&FlakeApp> {
        self.flakes.iter().find(|f| f.id == id)
    }

    /// Adds or replaces a flake app (an update keeps its place).
    pub fn upsert_flake(&mut self, app: FlakeApp) -> Option<FlakeApp> {
        match self.flakes.iter_mut().find(|f| f.id == app.id) {
            Some(old) => Some(std::mem::replace(old, app)),
            None => {
                self.flakes.push(app);
                None
            }
        }
    }

    pub fn remove_flake(&mut self, id: &str) -> Option<FlakeApp> {
        let i = self.flakes.iter().position(|f| f.id == id)?;
        Some(self.flakes.remove(i))
    }

    pub fn remove_recipe_user(&mut self, id: &str, user: &str) -> Option<RecipeApp> {
        let i = self.recipes.iter().position(|r| r.id == id)?;
        let before = self.recipes[i].clone();
        if !before.users.iter().any(|u| u == user) {
            return None;
        }
        self.recipes[i].users.retain(|u| u != user);
        if self.recipes[i].users.is_empty() {
            self.recipes.remove(i);
        }
        Some(before)
    }
}

/// "Anthropic PBC <support@anthropic.com>" -> "Anthropic PBC".
pub fn publisher(maintainer: &str) -> String {
    let name = maintainer.split('<').next().unwrap_or(maintainer).trim();
    if name.is_empty() {
        "an unknown publisher".into()
    } else {
        name.to_string()
    }
}

/// The package name a Nix store path belongs to:
/// `/nix/store/<hash>-rstudio-2026.11.1+204/share/…` gives `rstudio`, for
/// matching an installed `.desktop` file to its app (0.39.2's Library
/// icons). Everything from the first `-` that starts a version goes
/// (`artcraft-launcher-0.20.9-1` is `artcraft-launcher`).
pub fn store_pname(path: &str) -> Option<String> {
    let rest = path.split("/nix/store/").nth(1)?;
    let component = rest.split('/').next()?;
    let (_, named) = component.split_once('-')?;
    let b = named.as_bytes();
    let cut = (1..b.len())
        .find(|&i| b[i - 1] == b'-' && b[i].is_ascii_digit())
        .map_or(named.len(), |i| i - 1);
    let pname = &named[..cut];
    (!pname.is_empty()).then(|| pname.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_paths_name_their_package() {
        let p = |path: &str| store_pname(path);
        assert_eq!(
            p(
                "/nix/store/mvwb83wvf4655dynvxfc6kl8nnpd2hg0-rstudio-2026.11.1+204/share/applications/rstudio.desktop"
            ),
            Some("rstudio".into())
        );
        assert_eq!(
            p("/nix/store/abc-gimp-3.2.0/share/applications/gimp.desktop"),
            Some("gimp".into())
        );
        assert_eq!(
            p("/nix/store/abc-visual-studio-code-1.99/x"),
            Some("visual-studio-code".into())
        );
        assert_eq!(
            p("/nix/store/abc-steam-1.0.0.87-fhs/x"),
            Some("steam".into())
        );
        assert_eq!(
            p("/nix/store/abc-artcraft-launcher-0.20.9-1/share/applications/x.desktop"),
            Some("artcraft-launcher".into())
        );
        assert_eq!(p("/usr/share/applications/x.desktop"), None);
    }

    fn app(id: &str, version: &str) -> DebApp {
        DebApp {
            id: id.into(),
            version: version.into(),
            maintainer: "Anthropic".into(),
            summary: "Claude for desktop".into(),
            file: format!("{id}_{version}_amd64.deb"),
            sha256: "ab".repeat(32),
            size: 1234,
            url: None,
            depends: vec!["libgtk-3-0".into()],
            mode: Mode::Patch,
            mode_chosen: false,
            updated_by: None,
        }
    }

    #[test]
    fn a_missing_file_is_empty_and_round_trips() {
        let mut apps = Apps::parse(None).unwrap();
        assert_eq!(apps, Apps::default());
        assert!(apps.upsert(app("zed", "1")).is_none());
        assert!(apps.upsert(app("claude-desktop", "1")).is_none());
        let old = apps.upsert(app("claude-desktop", "2")).unwrap();
        assert_eq!(old.version, "1");
        let ids: Vec<_> = apps.debs.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["claude-desktop", "zed"]);
        let text = apps.to_json();
        assert!(text.contains("\"sha256\""));
        assert!(!text.contains("\"url\""), "absent URLs aren't written");
        assert_eq!(Apps::parse(Some(&text)).unwrap(), apps);
        assert_eq!(apps.remove("zed").unwrap().id, "zed");
        assert!(apps.remove("zed").is_none());
    }

    #[test]
    fn nixpkgs_apps_sit_beside_debs_and_old_files_still_read() {
        let old = r#"{"version":1,"debs":[]}"#;
        let mut apps = Apps::parse(Some(old)).unwrap();
        assert!(apps.nixpkgs.is_empty());
        let code = NixApp {
            attr: "vscode".into(),
            name: "Visual Studio Code".into(),
            version: "1.95.3".into(),
            instead_of: "code".into(),
            ..NixApp::default()
        };
        assert!(apps.upsert_nix(code.clone()).is_none());
        let text = apps.to_json();
        assert!(text.contains("\"insteadOf\": \"code\""));
        assert!(
            !text.contains("unfree") && !text.contains("pname"),
            "not written when unset"
        );
        let searched = NixApp {
            attr: "unrar".into(),
            name: "unrar".into(),
            unfree: true,
            pname: "unrar".into(),
            ..NixApp::default()
        };
        let mut more = apps.clone();
        more.upsert_nix(searched.clone());
        let text = more.to_json();
        assert!(text.contains("\"unfree\": true") && text.contains("\"pname\": \"unrar\""));
        assert_eq!(
            Apps::parse(Some(&text)).unwrap().nix("unrar"),
            Some(&searched)
        );
        let back = Apps::parse(Some(&text)).unwrap();
        assert_eq!(back.nix("vscode"), Some(&code));
        let mut back = back;
        assert_eq!(back.remove_nix("vscode").unwrap().attr, "vscode");
        assert!(back.remove_nix("vscode").is_none());
    }

    #[test]
    fn recipes_gain_and_lose_users() {
        let mut apps = Apps::parse(Some(r#"{"version":1,"debs":[]}"#)).unwrap();
        apps.add_recipe_user("docker", "Docker", "kyle", "get.docker.com");
        apps.add_recipe_user("docker", "Docker", "kyle", "get.docker.com");
        apps.add_recipe_user("docker", "Docker", "sam", "");
        assert_eq!(apps.recipe("docker").unwrap().users, ["kyle", "sam"]);
        let text = apps.to_json();
        assert!(text.contains("\"insteadOf\": \"get.docker.com\""));
        let mut back = Apps::parse(Some(&text)).unwrap();
        assert_eq!(back, apps);
        assert!(back.remove_recipe_user("docker", "nobody").is_none());
        assert!(back.remove_recipe_user("docker", "kyle").is_some());
        assert_eq!(back.recipe("docker").unwrap().users, ["sam"]);
        back.remove_recipe_user("docker", "sam").unwrap();
        assert!(back.recipes.is_empty());
    }

    #[test]
    fn translated_packages_merge_and_go() {
        let mut apps = Apps::default();
        let t = |debs: &[&str]| TranslatedApp {
            id: "command-demo".into(),
            name: "demo".into(),
            instead_of: "demo.example/install.sh".into(),
            debs: debs.iter().map(|d| d.to_string()).collect(),
            packages: vec![],
            libraries: vec![],
        };
        apps.upsert_translated(t(&["jq", "git", "jq"]));
        apps.upsert_translated(t(&["libfuse3-4", "git"]));
        assert_eq!(
            apps.translated("command-demo").unwrap().debs,
            ["git", "jq", "libfuse3-4"]
        );
        let back = Apps::parse(Some(&apps.to_json())).unwrap();
        assert_eq!(back, apps);
        let mut back = back;
        assert!(back.remove_translated("command-demo").is_some());
        assert!(back.translated.is_empty());
    }

    fn image(id: &str, version: &str) -> AppImageApp {
        AppImageApp {
            id: id.into(),
            name: "LocalSend".into(),
            version: version.into(),
            publisher: "Tien Do Nam".into(),
            summary: String::new(),
            file: format!("{id}-{version}.AppImage"),
            sha256: "cd".repeat(32),
            size: 99,
            url: Some(
                "https://github.com/localsend/localsend/releases/download/v1/x.AppImage".into(),
            ),
            update_info: None,
        }
    }

    #[test]
    fn appimages_sit_beside_debs_update_and_go() {
        let mut apps = Apps::default();
        assert!(!apps.to_json().contains("appimages"));
        apps.upsert(app("claude-desktop", "1.0"));
        assert_eq!(
            apps.upsert_appimage(image("org.localsend.localsend_app", "1.16")),
            None
        );
        let old = apps.upsert_appimage(image("org.localsend.localsend_app", "1.17"));
        assert_eq!(old.map(|o| o.version).as_deref(), Some("1.16"));
        let back = Apps::parse(Some(&apps.to_json())).unwrap();
        assert_eq!(back, apps);
        assert!(!apps.to_json().contains("\"updateInfo\""));
        assert!(
            apps.appimage_id_clash("claude-desktop", "Claude")
                .unwrap()
                .contains("from a .deb")
        );
        assert_eq!(
            apps.appimage_id_clash("org.localsend.localsend_app", "LocalSend"),
            None
        );
        assert_eq!(
            apps.remove_appimage("org.localsend.localsend_app")
                .map(|a| a.version)
                .as_deref(),
            Some("1.17")
        );
        assert!(apps.appimages.is_empty());
        // Files from before AppImages read as before.
        let old_file = r#"{"version":1,"debs":[]}"#;
        assert!(Apps::parse(Some(old_file)).unwrap().appimages.is_empty());
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let err = Apps::parse(Some(r#"{"version": 2, "debs": []}"#)).unwrap_err();
        assert!(err.contains("Update Gimbal OS"));
        assert!(Apps::parse(Some("{")).is_err());
        assert_eq!(Apps::parse(Some("  ")).unwrap(), Apps::default());
    }

    #[test]
    fn mode_is_lowercase_and_defaults_to_patch() {
        let text = r#"{"version":1,"debs":[{"id":"x","version":"1","maintainer":"m","summary":"s","file":"x.deb","sha256":"00","size":1}]}"#;
        let apps = Apps::parse(Some(text)).unwrap();
        assert_eq!(apps.debs[0].mode, Mode::Patch);
        let mut a = apps.debs[0].clone();
        a.mode = Mode::Fhs;
        assert!(
            serde_json::to_string(&a)
                .unwrap()
                .contains("\"mode\":\"fhs\"")
        );
    }
}
