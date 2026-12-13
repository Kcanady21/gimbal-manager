// SPDX-License-Identifier: GPL-3.0-or-later
//! `InstallMany` (gimbal-manager-prompts/M29-welcome.md, WL5): the welcome's
//! starter apps that change the system (NixOS packages, recipes, `.deb`s and
//! AppImages) in **one rebuild**. Each item gets the checks its single
//! install has (the same functions). If the rebuild fails, `apps.json` and
//! the GC roots go back, then the items are installed one at a time, so
//! the one that broke it is found and named and the rest still go in.

use std::os::fd::OwnedFd;

use gm_core::apps::{AppImageApp, Apps, DebApp, Mode, NixApp};
use gm_core::nixindex::Index;

use crate::service::{
    Job, PreparedAppImage, PreparedDeb, clean_url, nix_app, prepare_appimage, prepare_deb,
    read_apps, rebuild, set_root, write_apps,
};

/// A file the caller passes: the open file, `deb` or `appimage`, where it
/// was downloaded from, and its file name (an AppImage's last place for a
/// version).
pub(crate) struct ManyFile {
    pub fd: OwnedFd,
    pub kind: String,
    pub url: String,
    pub file_name: String,
}

enum What {
    Deb(Box<PreparedDeb>, String),
    AppImage(Box<PreparedAppImage>, String),
    Nix(NixApp),
    Recipe {
        id: String,
        name: String,
        channel: gm_core::apps::Channel,
    },
}

struct Item {
    label: String,
    what: What,
}

impl Item {
    /// The GC root's name and target, for files.
    fn root(&self) -> Option<(&str, &str)> {
        match &self.what {
            What::Deb(p, _) => Some((p.control.package.as_str(), p.store_path.as_str())),
            What::AppImage(p, _) => Some((p.meta.id.as_str(), p.store_path.as_str())),
            _ => None,
        }
    }

    fn is_deb(&self) -> bool {
        matches!(self.what, What::Deb(..))
    }
}

/// Adds `item` to `list`; a `.deb` in `mode` unless the person chose a
/// mode for it before (P5f F4), and marked as updated by `updated_by` (the
/// apt bridge, M30) or by whoever updated it before.
fn add(
    list: &mut Apps,
    index: &Index,
    item: &Item,
    mode: Mode,
    user: &str,
    updated_by: Option<&str>,
) -> Result<(), String> {
    match &item.what {
        What::Deb(p, url) => {
            let id = p.control.package.clone();
            let chosen = list.deb(&id).filter(|d| d.mode_chosen).map(|d| d.mode);
            let by = updated_by
                .map(str::to_string)
                .or_else(|| list.deb(&id).and_then(|d| d.updated_by.clone()));
            let _ = list.upsert(DebApp {
                id,
                version: p.control.version.clone(),
                maintainer: p.control.maintainer.clone(),
                summary: p.control.summary.clone(),
                file: p.file.clone(),
                sha256: p.sha256.clone(),
                size: p.size,
                url: clean_url(url),
                depends: p.control.depends.clone(),
                mode: chosen.unwrap_or(mode),
                mode_chosen: chosen.is_some(),
                updated_by: by,
            });
        }
        What::AppImage(p, url) => {
            if let Some(clash) = list.appimage_id_clash(&p.meta.id, &p.meta.name) {
                return Err(clash);
            }
            let _ = list.upsert_appimage(AppImageApp {
                id: p.meta.id.clone(),
                name: p.meta.name.clone(),
                version: p.meta.version.clone(),
                publisher: p.meta.publisher.clone(),
                summary: p.meta.summary.clone(),
                file: p.file.clone(),
                sha256: p.sha256.clone(),
                size: p.size,
                url: clean_url(url),
                update_info: p.update_info.clone(),
            });
        }
        What::Nix(app) => {
            let _ = list.upsert_nix(app.clone());
        }
        What::Recipe { id, name, channel } => {
            if index.recipes.contains_key(id) {
                crate::service::add_recipe(list, index, id, user, "", *channel);
            } else {
                list.add_recipe_user(id, name, user, "");
            }
        }
    }
    Ok(())
}

fn names(labels: &[String]) -> String {
    match labels {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The job's message, and History's record: an install the bridge asked
/// for says who asked ("ArtCraft Launcher installed PhotoCraft 0.24.3.").
fn finish(done: &[String], failed: &[String], by: Option<&str>) -> String {
    match by {
        Some(name) if !done.is_empty() => {
            let mut out = gm_core::aptbridge::installed_by(name, done);
            for f in failed {
                out.push(' ');
                out.push_str(f);
            }
            out
        }
        _ => message(done, failed),
    }
}

/// "Installed 3 apps: Firefox, Steam and Claude." plus what couldn't be.
fn message(done: &[String], failed: &[String]) -> String {
    let mut out = match done.len() {
        0 => String::new(),
        1 => format!("Installed {}.", done[0]),
        n => format!("Installed {n} apps: {}.", names(done)),
    };
    for f in failed {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(f);
    }
    out
}

pub(crate) async fn install_many(
    job: &mut Job,
    packages: Vec<(String, String, String)>,
    files: Vec<ManyFile>,
    user: &str,
    updated_by: &str,
) -> Result<String, String> {
    let config = job.config().clone();
    let index = Index::parse(std::fs::read_to_string(&config.nix_index).ok().as_deref());
    // Only an app gimbal-nix lists for the bridge (M30), never a name the
    // caller made up.
    let updated_by = match updated_by {
        "" => None,
        id if index.apt_bridge.contains_key(id) => Some(id),
        id => return Err(format!("“{id}” isn't an app Gimbal's apt bridge serves.")),
    };
    let by_name = updated_by
        .and_then(|id| index.apt_bridge.get(id))
        .map(|b| b.name.as_str());
    let mut items: Vec<Item> = Vec::new();
    // Items refused before any rebuild, already in words.
    let mut failed: Vec<String> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    let current = Apps::parse(read_apps(&config)?.as_deref())?;

    for (kind, id, channel) in packages {
        let channel = match channel.as_str() {
            "" => gm_core::apps::Channel::Stable,
            c => match gm_core::apps::Channel::parse(c) {
                Some(c) => c,
                None => {
                    failed.push(format!("“{c}” isn't a version Gimbal knows."));
                    continue;
                }
            },
        };
        match kind.as_str() {
            "nix" => match nix_app(&config, &id, "", channel) {
                Ok(app) => items.push(Item {
                    label: app.name.clone(),
                    what: What::Nix(app),
                }),
                Err(e) => failed.push(e),
            },
            "recipe" => match index.recipes.get(&id) {
                Some(r)
                    if current
                        .recipe(&id)
                        .is_some_and(|have| have.users.iter().any(|u| u == user)) =>
                {
                    done.push(r.name.clone());
                }
                Some(r) => items.push(Item {
                    label: r.name.clone(),
                    what: What::Recipe {
                        id: id.clone(),
                        name: r.name.clone(),
                        channel,
                    },
                }),
                None => failed.push(format!("“{id}” isn't one of Gimbal's recipes.")),
            },
            other => failed.push(format!(
                "“{other}” isn't something Gimbal installs this way."
            )),
        }
    }
    for f in files {
        match f.kind.as_str() {
            "deb" => match prepare_deb(job, f.fd).await {
                Ok(p) => {
                    // A short summary names it; a long one (a sentence)
                    // doesn't read well in a list, so the package name.
                    let s = &p.control.summary;
                    let label = if updated_by.is_some() {
                        // For the bridge's History line: the name people
                        // know and the version (M30 AB4).
                        let name = crate::service::deb_desktop_name(&config, &p.store_path)
                            .unwrap_or_else(|| p.control.package.clone());
                        format!(
                            "{name} {}",
                            gm_core::aptbridge::short_version(&p.control.version)
                        )
                    } else if s.is_empty() || s.len() > 40 || s.ends_with('.') {
                        p.control.package.clone()
                    } else {
                        s.clone()
                    };
                    items.push(Item {
                        label,
                        what: What::Deb(Box::new(p), f.url),
                    })
                }
                Err(e) => failed.push(e),
            },
            "appimage" => match prepare_appimage(job, f.fd, &f.file_name).await {
                Ok(p) => items.push(Item {
                    label: p.meta.name.clone(),
                    what: What::AppImage(Box::new(p), f.url),
                }),
                Err(e) => failed.push(e),
            },
            other => failed.push(format!(
                "“{other}” isn't something Gimbal installs this way."
            )),
        }
    }
    if items.is_empty() {
        return match (done.is_empty(), failed.is_empty()) {
            (true, true) => Ok("Nothing to install.".into()),
            (true, false) => Err(message(&[], &failed)),
            (false, _) => Ok(finish(&done, &failed, by_name)),
        };
    }
    job.log(&format!(
        "Installing together: {}",
        items
            .iter()
            .map(|i| i.label.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));

    let old_text = read_apps(&config)?;
    let old_roots: Vec<(String, Option<String>)> = items
        .iter()
        .filter_map(|i| i.root())
        .map(|(id, _)| {
            let old = std::fs::read_link(config.gcroots.join(id))
                .ok()
                .map(|p| p.to_string_lossy().to_string());
            (id.to_string(), old)
        })
        .collect();
    std::fs::create_dir_all(&config.gcroots).map_err(|e| e.to_string())?;
    let put_back = |text: Option<String>, roots: Vec<(String, Option<String>)>| async move {
        let c = config.clone();
        let r = write_apps(&c, text.as_deref());
        for (id, old) in roots {
            let _ = set_root(&c, &id, old.as_deref()).await;
        }
        r
    };

    // All together: one rebuild.
    let mut list = Apps::parse(old_text.as_deref())?;
    let mut together = Vec::new();
    for item in items {
        match add(&mut list, &index, &item, Mode::Patch, user, updated_by) {
            Ok(()) => together.push(item),
            Err(e) => failed.push(e),
        }
    }
    for item in &together {
        if let Some((id, target)) = item.root() {
            set_root(job.config(), id, Some(target)).await?;
        }
    }
    write_apps(job.config(), Some(&list.to_json()))?;
    if rebuild(job).await? {
        done.extend(together.iter().map(|i| i.label.clone()));
        return Ok(finish(&done, &failed, by_name));
    }
    put_back(old_text.clone(), old_roots).await?;
    job.log(
        "Installing them together failed. Trying them one at a time, to find the one that broke it.",
    );

    // One at a time: what works stays.
    let mut kept = old_text;
    let total = together.len();
    for (n, item) in together.into_iter().enumerate() {
        job.progress(
            0.05 + 0.9 * n as f64 / total.max(1) as f64,
            &format!("Trying {} on its own", item.label),
        );
        let root = item.root().map(|(id, target)| {
            let old = std::fs::read_link(job.config().gcroots.join(id))
                .ok()
                .map(|p| p.to_string_lossy().to_string());
            (id.to_string(), target.to_string(), old)
        });
        let mut worked = false;
        let modes: &[Mode] = if item.is_deb() {
            &[Mode::Patch, Mode::Fhs]
        } else {
            &[Mode::Patch]
        };
        for mode in modes {
            let mut list = Apps::parse(kept.as_deref())?;
            if let Err(e) = add(&mut list, &index, &item, *mode, user, updated_by) {
                failed.push(e);
                break;
            }
            if let Some((id, target, _)) = &root {
                set_root(job.config(), id, Some(target)).await?;
            }
            let text = list.to_json();
            write_apps(job.config(), Some(&text))?;
            if rebuild(job).await? {
                kept = Some(text);
                worked = true;
                break;
            }
            // Compatibility mode can't help a build that stopped before
            // anything was built.
            if job.blocker().is_some() {
                break;
            }
            if *mode == Mode::Patch && item.is_deb() {
                job.log(&format!(
                    "{} failed. Trying again in compatibility mode (FHS environment).",
                    item.label
                ));
            }
        }
        if worked {
            done.push(item.label);
        } else {
            write_apps(job.config(), kept.as_deref())?;
            if let Some((id, _, old)) = root {
                set_root(job.config(), &id, old.as_deref()).await?;
            }
            failed.push(match job.blocker() {
                Some(b) => format!(
                    "{} couldn't be installed (the build stopped at {}: {}).",
                    item.label, b.name, b.why
                ),
                None => format!(
                    "{} couldn't be installed; the build log is under Details.",
                    item.label
                ),
            });
        }
    }
    if done.is_empty() {
        // Nothing changed: the system is as it was.
        return Err(format!("{} Nothing was changed.", message(&[], &failed)));
    }
    Ok(finish(&done, &failed, by_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_what_went_in_and_what_didnt() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(message(&s(&["Firefox"]), &[]), "Installed Firefox.");
        assert_eq!(
            message(&s(&["firefox", "Steam", "Claude"]), &[]),
            "Installed 3 apps: firefox, Steam and Claude."
        );
        assert_eq!(
            message(&s(&["a", "b"]), &s(&["Zoom couldn't be installed."])),
            "Installed 2 apps: a and b. Zoom couldn't be installed."
        );
        assert_eq!(message(&[], &s(&["x."])), "x.");
    }
}
