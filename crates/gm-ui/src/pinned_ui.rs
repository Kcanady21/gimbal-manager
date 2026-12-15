// SPDX-License-Identifier: GPL-3.0-or-later
//! Pinned Library apps in the Library rows (gimbal-manager-prompts/
//! M45-pin-any-library-app.md, R3, R4, R7): the pinned words, "Check for
//! update", the result on the row, and "Update" once a newer version was
//! found.

use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::appimage_update::Available;
use gm_core::auto_update::{self as au, Switch};
use gm_core::page::Kind;
use gm_core::pinned::{self as pin, PinnedApp, PinnedCheck};

use crate::apps_page::{self, AppsPage, Job, Source};

/// One pinned row's last check result, kept until the next check.
#[derive(Debug, Clone)]
pub struct PinnedResult {
    pub check: PinnedCheck,
    /// A `.deb` or AppImage's download details, for Update.
    pub available: Option<Available>,
}

/// Reads `apps-pinned.json` and the automatic-update choices into `page`.
pub fn refresh(page: &AppsPage) {
    let pinned = gm_system::auto_update::read_pinned(&page.source.pinned_path());
    page.pinned.replace(pinned);
    // Results for apps that are gone or no longer pinned don't show.
    page.pinned_checks.borrow_mut().retain(|id, _| {
        let apps = page.apps.borrow();
        apps.deb(id).is_some()
            || apps.appimage(id).is_some()
            || apps.nix(id).is_some()
            || apps.recipe(id).is_some()
            || apps.translated(id).is_some()
            || page.flatpaks.borrow().iter().any(|f| &f.id == id)
    });
}

pub fn is_pinned(page: &AppsPage, kind: Switch, id: &str) -> bool {
    au::is_pinned(&page.auto.borrow(), kind, id)
}

/// R6: M40's saved "off" choices (or a pin file out of step with the
/// switches) are brought into `apps-pinned.json` at the app's current
/// version. Only system-managed apps; Flatpaks are masked once their
/// installation is read.
pub fn sync_choices(page: &Rc<AppsPage>) {
    let apps = page.apps.borrow().clone();
    let mut wanted: Vec<(String, bool)> = Vec::new();
    let pinned = page.pinned.borrow().clone();
    let auto = page.auto.borrow().clone();
    let mut consider = |id: &str, kind: Switch| {
        let want = !auto.is_on(kind, id);
        if want != pinned.contains_key(id) {
            wanted.push((id.to_string(), want));
        }
    };
    for n in &apps.nixpkgs {
        consider(&n.attr, Switch::Nix);
    }
    for r in &apps.recipes {
        let kind = if r.id == gm_core::auto_update::MAYA {
            Switch::Maya
        } else {
            Switch::Recipe
        };
        consider(&r.id, kind);
    }
    for t in &apps.translated {
        consider(&t.id, Switch::Translated);
    }
    for d in &apps.debs {
        consider(&d.id, Switch::Deb);
    }
    for a in &apps.appimages {
        consider(&a.id, Switch::AppImage);
    }
    if !wanted.is_empty() {
        set_system_pins(page, &wanted);
    }
}

/// The version shown in "Pinned at VERSION." (R7): the pinned entry's
/// version when it has one, else what the row knows.
pub fn pinned_version(page: &AppsPage, kind: Switch, id: &str, known: &str) -> String {
    if matches!(
        kind,
        Switch::Nix | Switch::Recipe | Switch::Translated | Switch::Maya
    ) && let Some(entry) = page.pinned.borrow().get(id)
        && !entry.version.is_empty()
    {
        return entry.version.clone();
    }
    let k = known.trim();
    if !k.is_empty() {
        return k.to_string();
    }
    let apps = page.apps.borrow();
    let index = page.source.index();
    let v = pin::index_version(&index, &apps, id);
    if !v.is_empty() {
        return v;
    }
    String::new()
}

/// The subtitle addition for a pinned row (R7), or empty when it's not
/// pinned.
pub fn suffix(page: &AppsPage, kind: Switch, id: &str, known: &str) -> String {
    if !is_pinned(page, kind, id) {
        return String::new();
    }
    let version = pinned_version(page, kind, id, known);
    format!(" · {}", au::pinned_text(&version))
}

/// The check result kept on the row (R3), or empty.
pub fn result_suffix(page: &AppsPage, kind: Switch, id: &str) -> String {
    if !is_pinned(page, kind, id) {
        return String::new();
    }
    match page.pinned_checks.borrow().get(id) {
        Some(r) => format!(" · {}", r.check.line()),
        None => String::new(),
    }
}

/// Adds "Check for update" and, once a newer version was found, "Update"
/// to a pinned row.
pub fn add_suffix_buttons(
    page: &Rc<AppsPage>,
    row: &adw::ActionRow,
    kind: Switch,
    id: &str,
    name: &str,
) {
    if !is_pinned(page, kind, id) {
        return;
    }
    let found = page
        .pinned_checks
        .borrow()
        .get(id)
        .is_some_and(|r| r.check.available());
    if found {
        let update = gtk::Button::builder()
            .label("Update")
            .valign(gtk::Align::Center)
            .build();
        update.add_css_class("suggested-action");
        update.set_widget_name(&format!("update-{id}"));
        let (p, id2, name2) = (page.clone(), id.to_string(), name.to_string());
        update.connect_clicked(move |_| update_pinned(&p, id2.clone(), name2.clone()));
        row.add_suffix(&update);
    }
    let check = gtk::Button::builder()
        .label("Check for update")
        .valign(gtk::Align::Center)
        .build();
    check.set_widget_name(&format!("check-update-{id}"));
    let (p, id2, name2) = (page.clone(), id.to_string(), name.to_string());
    check.connect_clicked(move |_| check_pinned(&p, id2.clone(), name2.clone()));
    row.add_suffix(&check);
}

fn kind_of_installed(page: &AppsPage, id: &str) -> Option<Kind> {
    let apps = page.apps.borrow();
    if apps.deb(id).is_some() {
        Some(Kind::Deb)
    } else if apps.appimage(id).is_some() {
        Some(Kind::AppImage)
    } else if apps.nix(id).is_some() {
        Some(Kind::Nix)
    } else if apps.recipe(id).is_some() {
        Some(Kind::Recipe)
    } else if apps.translated(id).is_some() {
        Some(Kind::Translated)
    } else if page.flatpaks.borrow().iter().any(|f| f.id == id) {
        Some(Kind::Flatpak)
    } else {
        None
    }
}

/// R3: checks one app now, ignoring caches, without installing anything.
pub fn check_pinned(page: &Rc<AppsPage>, id: String, name: String) {
    let Some(kind) = kind_of_installed(page, &id) else {
        return;
    };
    let source = page.source.clone();
    let apps = page.apps.borrow().clone();
    let index = page.source.index();
    let pinned_version = page
        .pinned
        .borrow()
        .get(&id)
        .map(|e| e.version.clone())
        .filter(|v| !v.is_empty());
    let flatpaks = page.flatpaks.borrow().clone();
    let maya_status = page.maya.borrow().clone();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let input = CheckInput {
            source: &source,
            apps: &apps,
            index: &index,
            kind,
            id: &id,
            pinned_version,
            flatpaks,
            maya_status,
        };
        let result = check_kind(&input).await;
        let _ = name;
        p.pinned_checks.borrow_mut().insert(id, result);
        apps_page::draw(&p);
    });
}

struct CheckInput<'a> {
    source: &'a Source,
    apps: &'a gm_core::apps::Apps,
    index: &'a gm_core::nixindex::Index,
    kind: Kind,
    id: &'a str,
    pinned_version: Option<String>,
    flatpaks: Vec<gm_core::flatpak::Installed>,
    maya_status: Option<gm_core::maya_update::Status>,
}

async fn check_kind(input: &CheckInput<'_>) -> PinnedResult {
    let CheckInput {
        source,
        apps,
        index,
        kind,
        id,
        pinned_version,
        flatpaks,
        maya_status,
    } = input;
    let (kind, id) = (*kind, *id);
    let flatpaks = flatpaks.clone();
    let maya_status = maya_status.clone();
    let pinned_version = pinned_version.clone();
    match kind {
        Kind::Deb => {
            let Some(d) = apps.deb(id).cloned() else {
                return failed("The .deb isn't installed any more.");
            };
            let source: Source = (*source).clone();
            let hand = index.deb_updates.clone();
            let result: Result<(PinnedCheck, Option<Available>), String> =
                gio::spawn_blocking(move || check_deb_one(&source, &d, &hand))
                    .await
                    .unwrap_or_else(|_| Err("The check failed.".into()));
            match result {
                Ok((check, available)) => PinnedResult { check, available },
                Err(e) => failed(&e),
            }
        }
        Kind::AppImage => {
            let Some(a) = apps.appimage(id).cloned() else {
                return failed("The AppImage isn't installed any more.");
            };
            let source: Source = (*source).clone();
            let result: Result<(PinnedCheck, Option<Available>), String> =
                gio::spawn_blocking(move || check_appimage_one(&source, &a))
                    .await
                    .unwrap_or_else(|_| Err("The check failed.".into()));
            match result {
                Ok((check, available)) => PinnedResult { check, available },
                Err(e) => failed(&e),
            }
        }
        Kind::Flatpak => {
            let Some(app) = flatpaks.into_iter().find(|f| f.id == id) else {
                return failed("The Flatpak isn't installed any more.");
            };
            let source: Source = (*source).clone();
            let app2 = app.clone();
            let result = gio::spawn_blocking(move || {
                let flatpak = crate::flatpak_ui::flatpak_for(&source);
                let updates = flatpak
                    .updates()
                    .map_err(|e| format!("Couldn't reach Flathub: {e}"))?;
                let found = updates
                    .into_iter()
                    .find(|u| u.id == app2.id && u.version != app2.version);
                Ok::<_, String>(pin::check_known(
                    &app2.version,
                    found.map(|u| u.version),
                    None,
                ))
            })
            .await
            .unwrap_or_else(|_| Err("The check failed.".into()));
            match result {
                Ok(check) => PinnedResult {
                    check,
                    available: None,
                },
                Err(e) => failed(&e),
            }
        }
        Kind::Recipe if id == gm_core::maya_setup::RECIPE => {
            let program = source.maya_program();
            let installed = maya_status
                .as_ref()
                .and_then(|s| s.installed.clone())
                .unwrap_or_default();
            let result = gio::spawn_blocking(move || {
                let Some(program) = program else {
                    return Err("Project Maya isn't set up.".into());
                };
                let s = gm_system::maya::status(&program)?;
                let from = s.installed.clone().unwrap_or_default();
                let to = s.latest.clone().filter(|_| s.newer && s.error.is_none());
                Ok::<_, String>((from, to))
            })
            .await
            .unwrap_or_else(|_| Err("The check failed.".into()));
            match result {
                Ok((from, to)) => {
                    let from = if from.is_empty() { installed } else { from };
                    PinnedResult {
                        check: pin::check_known(&from, to, None),
                        available: None,
                    }
                }
                Err(e) => failed(&e),
            }
        }
        Kind::Nix | Kind::Recipe | Kind::Translated => {
            let apps2: gm_core::apps::Apps = (*apps).clone();
            let index2: gm_core::nixindex::Index = (*index).clone();
            let source: Source = (*source).clone();
            let id2 = id.to_string();
            let result = async {
                let newest = newest_index(&source).await?;
                let installed = pinned_version
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| pin::index_version(&index2, &apps2, &id2));
                let mut check = pin::check_system(&installed, &newest, &apps2, &id2);
                if let PinnedCheck::Available { to, next, .. } = &mut check
                    && next.is_none()
                    && let Some((input, _)) = pin::newest_for(&newest, &apps2, &id2)
                    && let Some(src) = newest.inputs.get(input)
                    && pin::valid_pin(&src.rev, &src.nar_hash)
                {
                    *next = Some(PinnedApp {
                        rev: src.rev.clone(),
                        nar_hash: src.nar_hash.clone(),
                        version: to.clone(),
                    });
                }
                Ok::<_, String>(check)
            }
            .await;
            match result {
                Ok(check) => PinnedResult {
                    check,
                    available: None,
                },
                Err(e) => failed(&e),
            }
        }
    }
}

fn failed(why: &str) -> PinnedResult {
    PinnedResult {
        check: PinnedCheck::Failed(why.trim_end_matches('.').to_string()),
        available: None,
    }
}

fn check_deb_one(
    source: &Source,
    d: &gm_core::apps::DebApp,
    hand: &BTreeMap<String, gm_core::deb_update::SourceEntry>,
) -> Result<(PinnedCheck, Option<Available>), String> {
    let saved = gm_system::deb_update::read_sources(&source.deb_sources());
    let q = gm_core::deb_update::query(d, hand, &saved);
    type FetchFn = Box<dyn Fn(&str, Option<&str>) -> Result<String, String>>;
    type RedirectFn = Box<dyn Fn(&str) -> Result<String, String>>;
    let (fetch, redirect): (FetchFn, RedirectFn) = match source {
        Source::System => (
            Box::new(gm_system::appimage_update::fetch),
            Box::new(gm_system::deb_update::redirect),
        ),
        Source::Fake(dir) => {
            let (f, r) = apps_page::fake_web(dir);
            (Box::new(f), Box::new(r))
        }
    };
    let check = gm_system::deb_update::check_one(d, q.as_ref(), &fetch, &redirect);
    if let Some(e) = &check.error {
        return Ok((PinnedCheck::Failed(e.clone()), None));
    }
    let available = check
        .available
        .filter(|a| gm_core::debver::is_newer(&a.version, &d.version));
    if let Some(a) = available.clone() {
        let c = pin::check_known(&d.version, Some(a.version.clone()), None);
        return Ok((c, Some(a)));
    }
    // A link whose name never names its version: read it by downloading,
    // keeping nothing (R3 never installs).
    if check.weekly
        && let Some(q) = q.as_ref()
        && let gm_core::deb_update::Source::Fixed(url) = &q.source
    {
        let dir = glib::user_cache_dir()
            .join("gimbal-manager")
            .join("downloads");
        let ctx = glib::MainContext::new();
        let res = ctx.with_thread_default(|| {
            ctx.block_on(gm_system::deb_update::download_check(
                d,
                url,
                &dir,
                "dpkg-deb",
                |_| {},
            ))
        });
        match res {
            Ok(Ok((found, file))) => {
                if let Some(f) = file {
                    let _ = std::fs::remove_file(f);
                }
                let newer = gm_core::debver::is_newer(&found.version, &d.version);
                let available = newer.then_some(gm_core::appimage_update::Available {
                    version: found.version.clone(),
                    url: found.url.clone(),
                    file_name: found.file_name.clone(),
                    sha256: found.sha256.clone(),
                    sha1: found.sha1.clone(),
                    size: found.size,
                });
                return Ok((
                    pin::check_known(
                        &d.version,
                        available.as_ref().map(|a| a.version.clone()),
                        None,
                    ),
                    available,
                ));
            }
            Ok(Err(e)) => return Ok((PinnedCheck::Failed(e), None)),
            Err(e) => return Ok((PinnedCheck::Failed(e.to_string()), None)),
        }
    }
    Ok((pin::check_known(&d.version, None, None), None))
}

fn check_appimage_one(
    source: &Source,
    a: &gm_core::apps::AppImageApp,
) -> Result<(PinnedCheck, Option<Available>), String> {
    let check = match source {
        Source::Fake(dir) => {
            match apps_page::fake_checks(dir, std::slice::from_ref(a)).remove(&a.id) {
                Some(c) => c,
                None => return Err("Gimbal can't check this AppImage for updates.".into()),
            }
        }
        Source::System => {
            let gc = Path::new("/nix/var/nix/gcroots/gimbal");
            let sha1 = gm_system::appimage_update::installed_file(gc, &a.id)
                .and_then(|p| gm_system::appimage_update::sha1_of(&p));
            gm_system::appimage_update::check_one(a, &gm_system::appimage_update::fetch, &|| {
                sha1.clone()
            })
        }
    };
    if let Some(e) = &check.error {
        return Ok((PinnedCheck::Failed(e.clone()), None));
    }
    let available = check
        .available
        .filter(|av| gm_core::appimage_update::is_newer(a, av, None));
    let c = pin::check_known(
        &a.version,
        available.as_ref().map(|av| av.version.clone()),
        None,
    );
    Ok((c, available))
}

/// The newest Gimbal OS's index (B4): from the installed system when it's
/// the newest, else the cached index for the newest Gimbal OS commit. A
/// test override (`GIMBAL_MANAGER_NEWEST_INDEX`) reads a file directly.
async fn newest_index(source: &Source) -> Result<gm_core::nixindex::Index, String> {
    match source {
        Source::Fake(dir) => {
            let path = dir.join("newest-nixpkgs-apps.json");
            let path = if path.exists() {
                path
            } else {
                dir.join("nixpkgs-apps.json")
            };
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("Couldn't read the newest index: {e}"))?;
            Ok(gm_core::nixindex::Index::parse(Some(&text)))
        }
        Source::System => {
            if let Some(path) = std::env::var_os("GIMBAL_MANAGER_NEWEST_INDEX")
                && !path.is_empty()
            {
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("Couldn't read the newest index: {e}"))?;
                return Ok(gm_core::nixindex::Index::parse(Some(&text)));
            }
            let installed_text =
                std::fs::read_to_string(gm_core::nixindex::PATH).unwrap_or_default();
            let installed = gm_core::nixindex::Index::parse(Some(&installed_text));
            let current = std::fs::read_to_string("/etc/nixos/flake.lock")
                .ok()
                .and_then(|t| gm_core::sysupdate::parse_lock(&t));
            let current_rev = current.as_ref().map(|c| c.rev.clone());
            let newest = crate::library_page::latest(source, current.as_ref()).await;
            let crate::library_page::Latest::Known(rev) = newest else {
                return Ok(installed);
            };
            if current_rev.as_deref() == Some(rev.as_str()) {
                return Ok(installed);
            }
            let cache = glib::user_cache_dir()
                .join("gimbal-manager")
                .join(format!("nixpkgs-apps-{rev}.json"));
            if let Ok(text) = std::fs::read_to_string(&cache) {
                return Ok(gm_core::nixindex::Index::parse(Some(&text)));
            }
            let Some(origin) = current.as_ref().and_then(|c| c.origin.clone()) else {
                return Ok(installed);
            };
            let url = format!("{}#packages.x86_64-linux.nixpkgs-index", origin.at(&rev));
            let cache2 = cache.clone();
            let built = gio::spawn_blocking(move || {
                let out = std::process::Command::new("nix")
                    .args([
                        "--extra-experimental-features",
                        "nix-command flakes",
                        "build",
                        "--no-link",
                        "--print-out-paths",
                        &url,
                    ])
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let store = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let text = std::fs::read_to_string(
                    Path::new(&store).join("share/gimbal/nixpkgs-apps.json"),
                )
                .ok()?;
                if let Some(dir) = cache2.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&cache2, &text);
                Some(text)
            })
            .await
            .ok()
            .flatten();
            Ok(match built {
                Some(text) => gm_core::nixindex::Index::parse(Some(&text)),
                None => installed,
            })
        }
    }
}

/// R4: installs only this pinned app's newest version and leaves it pinned.
pub fn update_pinned(page: &Rc<AppsPage>, id: String, name: String) {
    let Some(kind) = kind_of_installed(page, &id) else {
        return;
    };
    let Some(result) = page.pinned_checks.borrow().get(&id).cloned() else {
        return;
    };
    let PinnedCheck::Available { to, next, .. } = result.check.clone() else {
        return;
    };
    let job = match kind {
        Kind::Deb => {
            let Some(av) = result.available else {
                return;
            };
            apps_page::update_deb_job(page, &id, &name, av)
        }
        Kind::AppImage => {
            let Some(av) = result.available else {
                return;
            };
            Job::UpdateAppImage {
                id,
                name,
                available: av,
            }
        }
        Kind::Flatpak => {
            let Some(app) = page.flatpaks.borrow().iter().find(|f| f.id == id).cloned() else {
                return;
            };
            Job::UpdateFlatpak {
                app: Some(app),
                name,
                version: to,
                pinned: true,
            }
        }
        Kind::Recipe if id == gm_core::maya_setup::RECIPE => Job::UpdateMaya {
            from: match &result.check {
                PinnedCheck::Available { from, .. } => from.clone(),
                _ => String::new(),
            },
            to,
            running: page.maya.borrow().as_ref().is_some_and(|s| s.running),
        },
        Kind::Nix | Kind::Recipe | Kind::Translated => {
            let Some(next) = next.or_else(|| page.pinned.borrow().get(&id).cloned()) else {
                apps_page::set_note(
                    page,
                    "Gimbal doesn't know which package set to use for this update.",
                    true,
                );
                return;
            };
            Job::UpdatePinned {
                id,
                name,
                rev: next.rev,
                nar_hash: next.nar_hash,
                version: to,
            }
        }
    };
    apps_page::run_then(
        page,
        job,
        Some(Box::new(move |p, ok| {
            if ok {
                crate::apps_page::draw(p);
            }
        })),
    );
}

/// Pins or unpins a system app through gimbald (or the tests' stand-in),
/// and masks/unmasks a Flatpak in its own installation.
pub fn set_pin_side_effect(page: &Rc<AppsPage>, kind: Switch, id: &str, pinned: bool) {
    match kind {
        Switch::Flatpak => {
            let source = page.source.clone();
            let flatpaks = page.flatpaks.borrow().clone();
            let Some(app) = flatpaks.into_iter().find(|f| f.id == id) else {
                return;
            };
            let p = page.clone();
            glib::spawn_future_local(async move {
                let flatpak = crate::flatpak_ui::flatpak_for(&source);
                let r = if pinned {
                    flatpak.mask(&app).await
                } else {
                    flatpak.unmask(&app).await
                };
                if let Err(e) = r {
                    apps_page::set_note(&p, &e, true);
                }
                apps_page::draw(&p);
            });
        }
        Switch::Nix
        | Switch::Recipe
        | Switch::Translated
        | Switch::Deb
        | Switch::AppImage
        | Switch::Maya => {
            set_system_pins(page, &[(id.to_string(), pinned)]);
        }
    }
}

/// Writes pins for several system apps at once: one gimbald SetPinned job
/// for the real system; the stand-in's file for the tests.
pub fn set_system_pins(page: &Rc<AppsPage>, wanted: &[(String, bool)]) {
    if wanted.is_empty() {
        return;
    }
    match &page.source {
        Source::Fake(dir) => {
            let apps = page.apps.borrow().clone();
            let index = page.source.index();
            let lock = std::fs::read_to_string(dir.join("flake.lock")).unwrap_or_default();
            let mut inputs = pin::parse_inputs(&lock);
            if inputs.is_empty() {
                let mut dummy = BTreeMap::new();
                dummy.insert(
                    pin::INPUT_NIXPKGS.to_string(),
                    pin::Source {
                        rev: "1111111111111111111111111111111111111111".into(),
                        nar_hash: "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
                    },
                );
                dummy.insert(
                    pin::INPUT_UNSTABLE.to_string(),
                    pin::Source {
                        rev: "2222222222222222222222222222222222222222".into(),
                        nar_hash: "sha256-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=".into(),
                    },
                );
                dummy.insert(
                    pin::INPUT_DOCKER.to_string(),
                    dummy[pin::INPUT_UNSTABLE].clone(),
                );
                dummy.insert(
                    pin::INPUT_TAILSCALE.to_string(),
                    dummy[pin::INPUT_UNSTABLE].clone(),
                );
                dummy.insert(pin::INPUT_R.to_string(), dummy[pin::INPUT_UNSTABLE].clone());
                inputs = dummy;
            }
            let path = page.source.pinned_path();
            let text = std::fs::read_to_string(&path).ok();
            let mut pinned = pin::parse(text.as_deref());
            for (id, on) in wanted {
                if *on {
                    if let Ok(entry) = pin::entry_for(&apps, &index, &inputs, id) {
                        pinned.insert(id.clone(), entry);
                    }
                } else {
                    pinned.remove(id);
                }
            }
            let dir = page.source.config_dir();
            let _ = dir;
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let text = if pinned.is_empty() {
                String::new()
            } else {
                pin::to_json(&pinned)
            };
            if text.is_empty() {
                let _ = std::fs::remove_file(&path);
            } else if let Err(e) = std::fs::write(&path, text) {
                apps_page::set_note(page, &format!("Couldn't save the pinned apps: {e}"), true);
            }
            page.pinned.replace(pinned);
        }
        Source::System => {
            let wanted = wanted.to_vec();
            let p = page.clone();
            glib::spawn_future_local(async move {
                let client = match gm_system::Client::system().await {
                    Ok(c) => c,
                    Err(e) => {
                        apps_page::set_note(&p, &e, true);
                        return;
                    }
                };
                match client.set_pinned(&wanted, |_| {}).await {
                    Ok(o) if o.ok => {}
                    Ok(o) => apps_page::set_note(&p, &o.message, true),
                    Err(e) => apps_page::set_note(&p, &e, true),
                }
                crate::pinned_ui::refresh(&p);
                crate::apps_page::draw(&p);
            });
        }
    }
}
