// SPDX-License-Identifier: GPL-3.0-or-later
//! Flatpak through its own command, as the user (gimbal-manager-prompts/
//! P5b-flatpaks-and-search.md, F1-F9). Flatpak keeps the only record of what
//! is installed; nothing here writes `apps.json`, and gimbald takes no part.
//! For the system installation Flatpak asks polkit itself, through its own
//! system helper.
//!
//! Every command runs with `LC_ALL=C.UTF-8`, because its output is read.
//! `Flatpak::fake` points everything at a folder and a stand-in program, for
//! the tests.

use std::path::{Path, PathBuf};
use std::process::Command;

use gm_core::catalog::{self, CatalogApp};
use gm_core::flatpak::{self as fp, Installation, Installed, Ref, RemoteInfo, Update};

/// Where Flatpak is, and the files Gimbal Manager reads beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Flatpak {
    /// `flatpak`, or the tests' stand-in.
    pub program: PathBuf,
    /// `/var/lib/flatpak`.
    pub system_dir: PathBuf,
    /// `~/.local/share/flatpak`.
    pub user_dir: PathBuf,
    /// Gimbal Manager's cache folder (the compact catalog).
    pub cache_dir: PathBuf,
}

/// Flathub's catalog under an installation folder.
const CATALOG: &str = "appstream/flathub/x86_64/active";

impl Flatpak {
    /// The real Flatpak.
    pub fn system() -> Flatpak {
        Flatpak {
            program: "flatpak".into(),
            system_dir: "/var/lib/flatpak".into(),
            user_dir: glib::user_data_dir().join("flatpak"),
            cache_dir: glib::user_cache_dir().join("gimbal-manager"),
        }
    }

    /// The tests' stand-in: `DIR/flatpak` and folders under DIR.
    pub fn fake(dir: &Path) -> Flatpak {
        Flatpak {
            program: dir.join("flatpak"),
            system_dir: dir.join("system"),
            user_dir: dir.join("user"),
            cache_dir: dir.join("cache"),
        }
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.env("LC_ALL", "C.UTF-8");
        c
    }

    /// Runs a quick command and returns what it printed, or Flatpak's
    /// reason in plain words.
    fn output(&self, args: &[&str]) -> Result<String, String> {
        let out = self.command().args(args).output().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "Flatpak isn't installed.".to_string()
            } else {
                format!("Couldn't run Flatpak: {e}")
            }
        })?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        if out.status.success() {
            Ok(text)
        } else {
            let err = String::from_utf8_lossy(&out.stderr);
            Err(fp::plain_error(&format!("{text}\n{err}")))
        }
    }

    /// Every installed app, both installations (F1). Runtimes aren't apps.
    pub fn installed(&self) -> Result<Vec<Installed>, String> {
        let columns = format!("--columns={}", fp::LIST_COLUMNS);
        self.output(&["list", "--app", &columns])
            .map(|t| fp::parse_list(&t))
    }

    /// The apps with an update waiting (F6). Asks the remote, so it needs the
    /// network.
    pub fn updates(&self) -> Result<Vec<Update>, String> {
        let columns = format!("--columns={}", fp::UPDATE_COLUMNS);
        self.output(&["remote-ls", "--updates", "--app", &columns])
            .map(|t| fp::parse_updates(&t))
    }

    /// `updates`, from a cache younger than a day unless `force` (F6).
    /// `None` when Flathub couldn't be asked.
    pub fn updates_cached(&self, force: bool) -> Option<Vec<Update>> {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Cached {
            checked: u64,
            updates: Vec<Update>,
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = self.cache_dir.join("flatpak-updates.json");
        if !force
            && let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(c) = serde_json::from_str::<Cached>(&text)
            && now.saturating_sub(c.checked) < 24 * 3600
        {
            return Some(c.updates);
        }
        let updates = self.updates().ok()?;
        let _ = std::fs::create_dir_all(&self.cache_dir);
        let cached = Cached {
            checked: now,
            updates,
        };
        if let Ok(text) = serde_json::to_string(&cached) {
            let _ = std::fs::write(&path, text);
        }
        Some(cached.updates)
    }

    /// Whether Flathub is set up in the system installation (F7).
    pub fn has_flathub(&self) -> bool {
        self.output(&["remotes", "--system", "--columns=name"])
            .is_ok_and(|t| t.lines().any(|l| l.trim() == fp::FLATHUB))
    }

    /// An app's details from Flathub (F8): `remote-info`, then its metadata
    /// as plain-word access lines.
    pub fn remote_info(&self, app: &Ref) -> Result<(RemoteInfo, Vec<String>), String> {
        let r = app.to_string();
        let info =
            fp::parse_remote_info(&self.output(&["remote-info", "--system", fp::FLATHUB, &r])?);
        let metadata = self.output(&[
            "remote-info",
            "--system",
            "--show-metadata",
            fp::FLATHUB,
            &r,
        ])?;
        Ok((info, fp::access_lines(&metadata)))
    }

    /// The files Flatpak touches on every change (F3).
    pub fn changed_files(&self) -> [PathBuf; 2] {
        [
            self.system_dir.join(".changed"),
            self.user_dir.join(".changed"),
        ]
    }

    /// Calls `on_change` whenever an installation changes, whoever changed
    /// it (Bazaar, a terminal, Gimbal Manager). Keep the monitors alive.
    pub fn watch(&self, on_change: impl Fn() + Clone + 'static) -> Vec<gio::FileMonitor> {
        use gio::prelude::*;
        self.changed_files()
            .iter()
            .filter_map(|path| {
                let monitor = gio::File::for_path(path)
                    .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
                    .ok()?;
                let f = on_change.clone();
                monitor.connect_changed(move |_, _, _, event| {
                    if matches!(
                        event,
                        gio::FileMonitorEvent::Changed
                            | gio::FileMonitorEvent::ChangesDoneHint
                            | gio::FileMonitorEvent::Created
                            | gio::FileMonitorEvent::AttributeChanged
                    ) {
                        f();
                    }
                });
                Some(monitor)
            })
            .collect()
    }

    /// Runs a change, passing each line Flatpak prints to `on_line`. A
    /// failure returns Flatpak's reason in plain words.
    pub async fn run(&self, args: &[&str], mut on_line: impl FnMut(&str)) -> Result<(), String> {
        let launcher = gio::SubprocessLauncher::new(
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
        );
        launcher.setenv("LC_ALL", "C.UTF-8", true);
        let mut argv: Vec<&std::ffi::OsStr> = vec![self.program.as_os_str()];
        argv.extend(args.iter().map(std::ffi::OsStr::new));
        let child = launcher.spawn(&argv).map_err(|e| {
            if e.matches(gio::IOErrorEnum::NotFound) {
                "Flatpak isn't installed.".to_string()
            } else {
                format!("Couldn't run Flatpak: {e}")
            }
        })?;
        let mut output = String::new();
        if let Some(stdout) = child.stdout_pipe() {
            use gio::prelude::*;
            let lines = gio::DataInputStream::new(&stdout);
            while let Ok(Some(bytes)) = lines.read_line_future(glib::Priority::DEFAULT).await {
                let text = String::from_utf8_lossy(&bytes);
                let text = text.trim_end();
                on_line(text);
                if output.len() < 200_000 {
                    output.push_str(text);
                    output.push('\n');
                }
            }
        }
        let _ = child.wait_future().await;
        if child.is_successful() {
            Ok(())
        } else {
            Err(fp::plain_error(&output))
        }
    }

    /// Installs an app from Flathub into the system installation (F7).
    pub async fn install(&self, app: &Ref, on_line: impl FnMut(&str)) -> Result<(), String> {
        let r = app.to_string();
        self.run(
            &[
                "install",
                "--system",
                "--noninteractive",
                "-y",
                fp::FLATHUB,
                &r,
            ],
            on_line,
        )
        .await
    }

    /// M45 F2/F3: the apps masked in an installation (`flatpak mask
    /// --system|--user` with no id lists them). Reading needs no helper
    /// and no password.
    pub fn masks(
        &self,
        installation: Installation,
    ) -> Result<std::collections::BTreeSet<String>, String> {
        let text = self.output(&["mask", installation.flag()])?;
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// M45 F2: reads the current masks and only runs `flatpak mask` when the
    /// app's state differs. For a user installation as the user; the system
    /// installation's masks go through gimbald (SetPinned).
    pub async fn set_mask_if_needed(&self, app: &Installed, masked: bool) -> Result<(), String> {
        if app.installation == Installation::System {
            return Err("System Flatpaks are masked through gimbald.".into());
        }
        let masks = self.masks(app.installation)?;
        if masks.contains(&app.id) == masked {
            return Ok(());
        }
        if masked {
            self.mask(app).await
        } else {
            self.unmask(app).await
        }
    }

    /// M45: masks an app in its own installation, so `flatpak update`
    /// (and the weekly window and Update all) skips it.
    pub async fn mask(&self, app: &Installed) -> Result<(), String> {
        self.run(&["mask", app.installation.flag(), &app.id], |_| {})
            .await
    }

    /// M45: removes an app's mask.
    pub async fn unmask(&self, app: &Installed) -> Result<(), String> {
        self.run(
            &["mask", "--remove", app.installation.flag(), &app.id],
            |_| {},
        )
        .await
    }

    /// M45 (R4): updates a pinned app: unmasks it, updates just that ref,
    /// then masks it again even if the update failed.
    pub async fn update_pinned(
        &self,
        app: &Installed,
        mut on_line: impl FnMut(&str),
    ) -> Result<(), String> {
        let unmasked = self.unmask(app).await;
        let updated = self.update(Some(app), &mut on_line).await;
        let masked = self.mask(app).await;
        updated?;
        unmasked?;
        masked?;
        Ok(())
    }

    /// Updates one app (with the runtime it needs), or everything (F6).
    pub async fn update(
        &self,
        app: Option<&Installed>,
        mut on_line: impl FnMut(&str),
    ) -> Result<(), String> {
        match app {
            Some(a) => {
                let r = a.app_ref();
                self.run(
                    &[
                        "update",
                        a.installation.flag(),
                        "--noninteractive",
                        "-y",
                        &r,
                    ],
                    on_line,
                )
                .await
            }
            None => {
                // Both installations; the user one has nothing to do when
                // nothing is installed there.
                self.run(
                    &["update", "--system", "--noninteractive", "-y"],
                    &mut on_line,
                )
                .await?;
                self.run(
                    &["update", "--user", "--noninteractive", "-y"],
                    &mut on_line,
                )
                .await
            }
        }
    }

    /// Removes an app (F5), keeping its files unless `delete_data`, then
    /// the runtimes nothing in that installation uses any more.
    pub async fn remove(
        &self,
        app: &Installed,
        delete_data: bool,
        mut on_line: impl FnMut(&str),
    ) -> Result<(), String> {
        let r = app.app_ref();
        let flag = app.installation.flag();
        let mut args = vec!["uninstall", flag, "--noninteractive", "-y"];
        if delete_data {
            args.push("--delete-data");
        }
        args.push(&r);
        self.run(&args, &mut on_line).await?;
        on_line("Removing shared parts no app uses any more");
        self.run(
            &["uninstall", flag, "--noninteractive", "-y", "--unused"],
            &mut on_line,
        )
        .await
    }

    /// Flathub's catalog file in the system installation.
    pub fn catalog_file(&self) -> PathBuf {
        self.system_dir.join(CATALOG).join("appstream.xml")
    }

    /// An app's cached icon from the catalog, the biggest there is.
    pub fn icon(&self, app: &CatalogApp) -> Option<PathBuf> {
        if app.icon.is_empty() || app.icon.contains('/') {
            return None;
        }
        ["128x128", "64x64"]
            .iter()
            .map(|size| {
                self.system_dir
                    .join(CATALOG)
                    .join("icons")
                    .join(size)
                    .join(&app.icon)
            })
            .find(|p| p.is_file())
    }

    /// Flathub's catalog (blocking; run it off the main thread). Read once
    /// into a compact cache keyed by the file's size and time, and from the
    /// cache after that. Empty when Flathub isn't set up yet.
    pub fn catalog(&self) -> Vec<CatalogApp> {
        let file = self.catalog_file();
        let Ok(meta) = std::fs::metadata(&file) else {
            return Vec::new();
        };
        let key = CacheKey {
            format: CACHE_FORMAT,
            size: meta.len(),
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0),
        };
        let cache = self.cache_dir.join("flathub-catalog.json");
        if let Ok(text) = std::fs::read_to_string(&cache)
            && let Ok(c) = serde_json::from_str::<Cached>(&text)
            && c.key == key
        {
            return c.apps;
        }
        let Ok(f) = std::fs::File::open(&file) else {
            return Vec::new();
        };
        let apps = catalog::parse(std::io::BufReader::with_capacity(1 << 20, f));
        let _ = std::fs::create_dir_all(&self.cache_dir);
        let cached = Cached { key, apps };
        if let Ok(text) = serde_json::to_string(&cached) {
            let tmp = cache.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &cache);
            }
        }
        cached.apps
    }
}

/// The cache's layout. A newer Gimbal Manager reading more of the catalog
/// (P5c added descriptions and screenshots) must not reuse an older cache:
/// the catalog file itself hasn't changed, so its size and time still match.
const CACHE_FORMAT: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
struct CacheKey {
    /// Missing in caches from before P5c (read as 0).
    #[serde(default)]
    format: u32,
    size: u64,
    modified: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Cached {
    key: CacheKey,
    apps: Vec<CatalogApp>,
}

/// The tests' stand-in `flatpak`: a shell script over files in its folder
/// (`apps.tsv` installed, `updates.tsv`, `available.tsv`, `info/ID`,
/// `meta/ID`), recording each call in `calls.log` and touching `.changed`
/// after a change, as Flatpak does. `fail` in its folder makes changes fail
/// the way a polkit refusal does; `fail-ID`, any update naming that app.
pub mod testing {
    use std::path::Path;

    pub const SCRIPT: &str = r#"#!/bin/sh
d="$(dirname "$0")"
tab="$(printf '\t')"
echo "$*" >> "$d/calls.log"
touch "$d/apps.tsv" "$d/updates.tsv" "$d/available.tsv"
changed() { mkdir -p "$d/$1"; touch "$d/$1/.changed"; }
where=system
for a in "$@"; do [ "$a" = "--user" ] && where=user; done
last=""
for a in "$@"; do last="$a"; done
id="$(echo "$last" | cut -d/ -f2)"
refused() {
  echo "Error: Failed to install org.freedesktop.Platform: Flatpak system operation Deploy not allowed for user"
  exit 1
}
case "$1" in
  list) cat "$d/apps.tsv" ;;
  remote-ls) cat "$d/updates.tsv" ;;
  remotes) echo flathub ;;
  remote-info)
    case "$*" in
      *--show-metadata*) cat "$d/meta/$id" 2>/dev/null || exit 1 ;;
      *) cat "$d/info/$id" 2>/dev/null || { echo "error: Nothing matches $id in remote flathub" >&2; exit 1; } ;;
    esac ;;
  install)
    [ -e "$d/fail" ] && refused
    echo "Installing runtime/org.freedesktop.Platform/x86_64/26.08"
    echo "Installing $last"
    grep "^$id$tab" "$d/available.tsv" >> "$d/apps.tsv" || { echo "error: Nothing matches $id in remote flathub"; exit 1; }
    changed system ;;
  uninstall)
    [ -e "$d/fail" ] && refused
    case "$*" in
      *--unused*) echo "Uninstalling runtime/org.freedesktop.Platform/x86_64/26.08"; exit 0 ;;
    esac
    grep -q "^$id$tab" "$d/apps.tsv" || { echo "error: No installed refs found for ‘$id’"; exit 1; }
    echo "Uninstalling $last"
    grep -v "^$id$tab" "$d/apps.tsv" > "$d/apps.new"; mv "$d/apps.new" "$d/apps.tsv"
    changed "$where" ;;
  mask)
    [ -e "$d/fail-mask" ] && { echo "error: mask failed"; exit 1; }
    mask_id=""
    for a in "$@"; do
      case "$a" in mask|--system|--user|--remove) ;; *) mask_id="$a" ;; esac
    done
    mkdir -p "$d/masks-$where"
    if [ -z "$mask_id" ]; then
      # No id: list the installation's masks (M45 F2).
      ls -1 "$d/masks-$where" 2>/dev/null || true
    elif echo "$*" | grep -q -- "--remove"; then
      rm -f "$d/masks-$where/$mask_id"
      echo "Removed mask $mask_id"
      changed "$where"
    else
      touch "$d/masks-$where/$mask_id"
      echo "Masked $mask_id"
      changed "$where"
    fi ;;
  update)
    [ -e "$d/fail" ] && refused
    # Every app ref named (M40 updates several at once); none means all.
    ids=" "
    for a in "$@"; do case "$a" in app/*) ids="$ids$(echo "$a" | cut -d/ -f2) " ;; esac; done
    for i in $ids; do
      [ -e "$d/fail-$i" ] && { echo "error: Failed to update $i: Could not connect to flathub"; exit 1; }
    done
    while IFS="$tab" read -r uid uversion ubranch uarch uorigin uref; do
      if [ "$ids" != " " ]; then case "$ids" in *" $uid "*) ;; *) continue ;; esac; fi
      if [ -e "$d/masks-$where/$uid" ]; then echo "Skipping masked $uref"; continue; fi
      echo "Updating $uref"
      awk -F'\t' -v OFS='\t' -v id="$uid" -v v="$uversion" '$1==id {$3=v} {print}' "$d/apps.tsv" > "$d/apps.new"
      mv "$d/apps.new" "$d/apps.tsv"
      grep -v "^$uid$tab" "$d/updates.tsv" > "$d/updates.new"; mv "$d/updates.new" "$d/updates.tsv"
    done < "$d/updates.tsv"
    changed "$where" ;;
  *) echo "error: unknown command $1"; exit 1 ;;
esac
"#;

    /// Writes the stand-in into `dir` and returns its path.
    pub fn install(dir: &Path) -> std::path::PathBuf {
        std::fs::create_dir_all(dir.join("system")).unwrap();
        std::fs::create_dir_all(dir.join("user")).unwrap();
        let path = dir.join("flatpak");
        crate::write_script(&path, SCRIPT).unwrap();
        path
    }

    /// One `flatpak list` row.
    pub fn row(id: &str, name: &str, version: &str, installation: &str) -> String {
        format!("{id}\t{name}\t{version}\tstable\tx86_64\tflathub\t{installation}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "gm-flatpak-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        testing::install(&d);
        d
    }

    fn block<T>(f: impl std::future::Future<Output = T>) -> T {
        glib::MainContext::new().block_on(f)
    }

    #[test]
    fn list_remove_and_update_through_the_stand_in() {
        let d = dir("lru");
        let f = Flatpak::fake(&d);
        std::fs::write(
            d.join("apps.tsv"),
            testing::row(
                "org.localsend.localsend_app",
                "LocalSend",
                "1.18.2",
                "system",
            ) + &testing::row("org.example.Tool", "Tool", "1.0", "user"),
        )
        .unwrap();
        std::fs::write(
            d.join("updates.tsv"),
            "org.localsend.localsend_app\t1.19.0\tstable\tx86_64\tflathub\tapp/org.localsend.localsend_app/x86_64/stable\n",
        )
        .unwrap();
        let apps = f.installed().unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!(f.updates().unwrap()[0].version, "1.19.0");

        let mut lines = Vec::new();
        block(f.update(Some(&apps[0]), |l| lines.push(l.to_string()))).unwrap();
        assert_eq!(
            lines,
            ["Updating app/org.localsend.localsend_app/x86_64/stable"]
        );
        assert_eq!(f.installed().unwrap()[0].version, "1.19.0");
        assert!(f.updates().unwrap().is_empty());

        // The user app: its own installation, and its files deleted.
        block(f.remove(&apps[1], true, |_| {})).unwrap();
        let calls = std::fs::read_to_string(d.join("calls.log")).unwrap();
        assert!(calls.contains(
            "uninstall --user --noninteractive -y --delete-data app/org.example.Tool/x86_64/stable"
        ));
        assert!(calls.contains("uninstall --user --noninteractive -y --unused"));
        assert!(d.join("user/.changed").exists());
        // The system app keeps its files.
        block(f.remove(&apps[0], false, |_| {})).unwrap();
        let calls = std::fs::read_to_string(d.join("calls.log")).unwrap();
        assert!(calls.contains(
            "uninstall --system --noninteractive -y app/org.localsend.localsend_app/x86_64/stable"
        ));
        assert!(f.installed().unwrap().is_empty());
    }

    #[test]
    fn masks_skip_updates_and_a_pinned_update_unmasks_updates_and_masks_again() {
        let d = dir("mask");
        let f = Flatpak::fake(&d);
        std::fs::write(
            d.join("apps.tsv"),
            testing::row("org.mozilla.firefox", "Firefox", "140", "system")
                + &testing::row("org.gimp.GIMP", "GIMP", "3.0", "system"),
        )
        .unwrap();
        std::fs::write(
            d.join("updates.tsv"),
            "org.mozilla.firefox\t141\tstable\tx86_64\tflathub\tapp/org.mozilla.firefox/x86_64/stable\n\
             org.gimp.GIMP\t3.1\tstable\tx86_64\tflathub\tapp/org.gimp.GIMP/x86_64/stable\n",
        )
        .unwrap();
        let apps = f.installed().unwrap();
        let firefox = apps.iter().find(|a| a.id == "org.mozilla.firefox").unwrap();
        // Listing masks and only masking what differs (M45 F2).
        assert!(f.masks(Installation::System).unwrap().is_empty());
        assert!(
            block(f.set_mask_if_needed(firefox, false)).is_err(),
            "system masks go through gimbald"
        );
        let mut user = firefox.clone();
        user.installation = Installation::User;
        block(f.set_mask_if_needed(&user, true)).unwrap();
        assert!(
            f.masks(Installation::User)
                .unwrap()
                .contains("org.mozilla.firefox")
        );
        let count_masking = || {
            std::fs::read_to_string(d.join("calls.log"))
                .unwrap_or_default()
                .lines()
                .filter(|l| *l == "mask --user org.mozilla.firefox")
                .count()
        };
        let before = count_masking();
        block(f.set_mask_if_needed(&user, true)).unwrap();
        assert_eq!(count_masking(), before, "already masked: no mask command");
        // Masked: even an explicit update leaves it at 140.
        block(f.mask(firefox)).unwrap();
        block(f.update(Some(firefox), |_| {})).unwrap();
        let after = f.installed().unwrap();
        let v = |id: &str| after.iter().find(|a| a.id == id).unwrap().version.clone();
        assert_eq!(v("org.mozilla.firefox"), "140");
        assert_eq!(v("org.gimp.GIMP"), "3.0");
        // R4: explicit Update on a pinned app unmasks, updates, masks again.
        let firefox = f
            .installed()
            .unwrap()
            .into_iter()
            .find(|a| a.id == "org.mozilla.firefox")
            .unwrap();
        block(f.update_pinned(&firefox, |_| {})).unwrap();
        let after = f.installed().unwrap();
        assert_eq!(
            after
                .iter()
                .find(|a| a.id == "org.mozilla.firefox")
                .unwrap()
                .version,
            "141"
        );
        assert!(d.join("masks-system/org.mozilla.firefox").exists());
        let log = std::fs::read_to_string(d.join("calls.log")).unwrap();
        let last: Vec<&str> = log
            .lines()
            .filter(|l| !l.starts_with("list ") && !l.starts_with("remote-ls "))
            .rev()
            .take(3)
            .collect();
        assert_eq!(
            last,
            [
                "mask --system org.mozilla.firefox",
                "update --system --noninteractive -y app/org.mozilla.firefox/x86_64/stable",
                "mask --remove --system org.mozilla.firefox",
            ],
            "{log}"
        );
        // A failed update still puts the mask back.
        let gimp = f
            .installed()
            .unwrap()
            .into_iter()
            .find(|a| a.id == "org.gimp.GIMP")
            .unwrap();
        block(f.mask(&gimp)).unwrap();
        std::fs::write(d.join("fail-org.gimp.GIMP"), "").unwrap();
        let err = block(f.update_pinned(&gimp, |_| {})).unwrap_err();
        assert!(err.contains("Could not connect to flathub"), "{err}");
        assert!(
            d.join("masks-system/org.gimp.GIMP").exists(),
            "re-masked after failure"
        );
        let log = std::fs::read_to_string(d.join("calls.log")).unwrap();
        assert_eq!(
            log.lines().next_back(),
            Some("mask --system org.gimp.GIMP"),
            "{log}"
        );
    }

    #[test]
    fn a_refusal_and_a_missing_app_say_why() {
        let d = dir("refuse");
        let f = Flatpak::fake(&d);
        std::fs::write(d.join("fail"), "").unwrap();
        let err = block(f.install(&Ref::flathub_app("org.x.Y"), |_| {})).unwrap_err();
        assert_eq!(err, "You didn't allow the change.");
        std::fs::remove_file(d.join("fail")).unwrap();
        let gone = Installed {
            id: "org.nope.Nope".into(),
            name: String::new(),
            version: String::new(),
            branch: "stable".into(),
            arch: "x86_64".into(),
            origin: "flathub".into(),
            installation: fp::Installation::System,
        };
        let err = block(f.remove(&gone, false, |_| {})).unwrap_err();
        assert!(err.starts_with("No installed refs found"), "{err}");
        let missing = Flatpak {
            program: d.join("nothing-here"),
            ..f
        };
        assert_eq!(missing.installed().unwrap_err(), "Flatpak isn't installed.");
    }

    #[test]
    fn install_and_remote_info() {
        let d = dir("install");
        let f = Flatpak::fake(&d);
        std::fs::write(
            d.join("available.tsv"),
            testing::row("org.x.Y", "Y", "2.0", "system"),
        )
        .unwrap();
        std::fs::create_dir_all(d.join("info")).unwrap();
        std::fs::create_dir_all(d.join("meta")).unwrap();
        std::fs::write(
            d.join("info/org.x.Y"),
            "Version: 2.0\nDownload Size: 3.0\u{a0}MB\n",
        )
        .unwrap();
        std::fs::write(
            d.join("meta/org.x.Y"),
            "[Context]\nshared=network;\nfilesystems=home;\n",
        )
        .unwrap();
        let (info, access) = f.remote_info(&Ref::flathub_app("org.x.Y")).unwrap();
        assert_eq!(info.download_size, "3.0 MB");
        assert_eq!(
            access,
            [
                "Can read and change everything in your home folder",
                "Can use the internet"
            ]
        );
        let mut stages = Vec::new();
        block(f.install(&Ref::flathub_app("org.x.Y"), |l| {
            stages.extend(gm_core::flatpak::stage(l))
        }))
        .unwrap();
        assert_eq!(
            stages,
            [
                "Installing org.freedesktop.Platform (shared parts)",
                "Installing org.x.Y"
            ]
        );
        assert_eq!(f.installed().unwrap()[0].id, "org.x.Y");
        assert!(d.join("system/.changed").exists());
        assert!(f.has_flathub());
        assert!(f.remote_info(&Ref::flathub_app("org.none.None")).is_err());
    }

    #[test]
    fn the_catalog_is_cached_and_read_again_when_it_changes() {
        let d = dir("catalog");
        let f = Flatpak::fake(&d);
        assert!(f.catalog().is_empty(), "no Flathub yet");
        let file = f.catalog_file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let one = |id: &str| {
            format!(
                "<component type=\"desktop-application\"><id>{id}</id><name>N</name><bundle type=\"flatpak\">app/{id}/x86_64/stable</bundle></component>"
            )
        };
        std::fs::write(
            &file,
            format!("<components>{}</components>", one("org.a.A")),
        )
        .unwrap();
        assert_eq!(f.catalog().len(), 1);
        assert!(d.join("cache/flathub-catalog.json").exists());
        // The cache is used while the file is the same: prove it by
        // changing the cache.
        let cache = d.join("cache/flathub-catalog.json");
        let text = std::fs::read_to_string(&cache)
            .unwrap()
            .replace("org.a.A", "org.c.C");
        std::fs::write(&cache, text).unwrap();
        assert_eq!(f.catalog()[0].id, "org.c.C");
        // A new catalog (another size) is read again.
        std::fs::write(
            &file,
            format!(
                "<components>{}{}</components>",
                one("org.a.A"),
                one("org.b.B")
            ),
        )
        .unwrap();
        let ids: Vec<String> = f.catalog().into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["org.a.A", "org.b.B"]);
        // A cache from before P5c (no format) is read again even though the
        // catalog file is the same (found in the build VM: pages without
        // descriptions or screenshots).
        let text = std::fs::read_to_string(&cache).unwrap();
        let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
        old["key"].as_object_mut().unwrap().remove("format");
        old["apps"][0]["id"] = "org.stale.Stale".into();
        std::fs::write(&cache, old.to_string()).unwrap();
        assert_eq!(f.catalog()[0].id, "org.a.A");
        // Icons: only a plain file name in the catalog's own folders.
        let icons = file.parent().unwrap().join("icons/64x64");
        std::fs::create_dir_all(&icons).unwrap();
        std::fs::write(icons.join("org.a.A.png"), "png").unwrap();
        let mut app = CatalogApp {
            icon: "org.a.A.png".into(),
            ..Default::default()
        };
        assert_eq!(f.icon(&app), Some(icons.join("org.a.A.png")));
        app.icon = "../../../etc/passwd".into();
        assert_eq!(f.icon(&app), None);
    }
}
