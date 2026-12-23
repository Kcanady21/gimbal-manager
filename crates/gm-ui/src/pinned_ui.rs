// SPDX-License-Identifier: GPL-3.0-or-later
//! Pinned Library apps in the Library rows (gimbal-manager-prompts/
//! M45-pin-any-library-app.md, R3, R4, R7): the pinned words, "Check for
//! update", the result on the row, and "Update" once a newer version was
//! found.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use adw::prelude::*;
use gm_core::appimage_update::Available;
use gm_core::auto_update::{self as au, Switch};
use gm_core::flatpak::Installation;
use gm_core::page::Kind;
use gm_core::pinned::{self as pin, PinnedApp, PinnedCheck};

use crate::apps_page::{self, AppsPage, Job, Source};

#[cfg(test)]
pub(crate) static NEWEST_INDEX_READS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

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

/// M45 F3: a row is pinned when the pin is actually there: `apps-pinned.json`
/// has its entry for system kinds, and the Flatpak is masked for Flatpaks.
/// (The saved switch choice alone doesn't count: the pin is written later.)
pub fn is_pinned(page: &AppsPage, kind: Switch, id: &str) -> bool {
    match kind {
        Switch::Flatpak => {
            let masks = page.flatpak_masks.borrow();
            if let Some(app) = page.flatpaks.borrow().iter().find(|f| f.id == id) {
                masks.has(app.installation, id)
            } else {
                masks.system.contains(id) || masks.user.contains(id)
            }
        }
        _ => page.pinned.borrow().contains_key(id),
    }
}

/// Whether a pin for `id` is being written now; its switch stays insensitive.
pub fn is_in_flight(page: &AppsPage, id: &str) -> bool {
    page.pins_in_flight.borrow().contains(id)
}

/// R6: M40's saved "off" choices (or a pin file out of step with the
/// switches) are brought into `apps-pinned.json` at the app's current
/// version. Only system-managed apps; Flatpaks are masked once their
/// installation is read. A failure reverts that app's switch to on and
/// leaves its reason on the row, so the next refresh doesn't retry it.
pub fn sync_choices(page: &Rc<AppsPage>) {
    let apps = page.apps.borrow().clone();
    let mut wanted: Vec<(String, bool)> = Vec::new();
    let pinned = page.pinned.borrow().clone();
    let auto = page.auto.borrow().clone();
    let mut consider = |id: &str, kind: Switch| {
        if page.pins_in_flight.borrow().contains(id) {
            return;
        }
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

/// R7's pinned sentence (M45 F4 adapts it for an install command).
pub fn pinned_line(page: &AppsPage, kind: Switch, id: &str, known: &str) -> Option<String> {
    if !is_pinned(page, kind, id) {
        return None;
    }
    let version = pinned_version(page, kind, id, known);
    Some(if kind == Switch::Translated {
        au::pinned_text_translated(&version)
    } else {
        au::pinned_text(&version)
    })
}

/// The subtitle addition for a pinned row (R7), or empty when it's not
/// pinned.
pub fn suffix(page: &AppsPage, kind: Switch, id: &str, known: &str) -> String {
    match pinned_line(page, kind, id, known) {
        Some(l) => format!(" · {l}"),
        None => String::new(),
    }
}

/// The check result kept on the row (R3), or empty. While a check runs it
/// says "Checking for an update…"; a failed pin's reason is shown once.
pub fn result_suffix(page: &AppsPage, kind: Switch, id: &str) -> String {
    if let Some(err) = page.pin_errors.borrow().get(id) {
        return format!(" · {err}");
    }
    if !is_pinned(page, kind, id) {
        return String::new();
    }
    if page.pinned_checking.borrow().contains(id) {
        return " · Checking for an update…".into();
    }
    match page.pinned_checks.borrow().get(id) {
        Some(r) => format!(" · {}", r.check.line()),
        None => String::new(),
    }
}

/// M45 F7: the pinned row's buttons ("Check for update", and "Update" once
/// a newer version was found) on their own line under the row, so the R7
/// sentence and the result aren't squeezed into a narrow column beside them.
pub fn extra_line(page: &Rc<AppsPage>, kind: Switch, id: &str, name: &str) -> Option<gtk::Widget> {
    if !is_pinned(page, kind, id) {
        return None;
    }
    let checking = page.pinned_checking.borrow().contains(id);
    let found = page
        .pinned_checks
        .borrow()
        .get(id)
        .is_some_and(|r| r.check.available());
    let line = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::End)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    line.set_widget_name(&format!("pinned-actions-{id}"));
    if found {
        let update = gtk::Button::builder()
            .label("Update")
            .valign(gtk::Align::Center)
            .build();
        update.add_css_class("suggested-action");
        update.set_widget_name(&format!("update-{id}"));
        let (p, id2, name2) = (page.clone(), id.to_string(), name.to_string());
        update.connect_clicked(move |_| update_pinned(&p, id2.clone(), name2.clone()));
        line.append(&update);
    }
    let check = gtk::Button::builder()
        .label("Check for update")
        .valign(gtk::Align::Center)
        .sensitive(!checking)
        .build();
    check.set_widget_name(&format!("check-update-{id}"));
    let (p, id2, name2) = (page.clone(), id.to_string(), name.to_string());
    check.connect_clicked(move |_| check_pinned(&p, id2.clone(), name2.clone()));
    line.append(&check);
    Some(line.upcast())
}

fn kind_of_installed(page: &AppsPage, id: &str) -> Option<Kind> {
    let apps = page.apps.borrow();
    if apps.deb(id).is_some() {
        Some(Kind::Deb)
    } else if apps.appimage(id).is_some() {
        Some(Kind::AppImage)
    } else if apps.tar(id).is_some() {
        Some(Kind::Tar)
    } else if apps.nix(id).is_some() {
        Some(Kind::Nix)
    } else if apps.recipe(id).is_some() {
        Some(Kind::Recipe)
    } else if apps.translated(id).is_some() {
        Some(Kind::Translated)
    } else if apps.flake(id).is_some() {
        Some(Kind::Flake)
    } else if page.flatpaks.borrow().iter().any(|f| f.id == id) {
        Some(Kind::Flatpak)
    } else {
        None
    }
}

/// R3: checks one app now, ignoring caches, without installing anything.
/// Only one check per app runs at a time; while it runs the row says so and
/// its button is insensitive (M45 F5).
pub fn check_pinned(page: &Rc<AppsPage>, id: String, name: String) {
    let Some(kind) = kind_of_installed(page, &id) else {
        return;
    };
    if !page.pinned_checking.borrow_mut().insert(id.clone()) {
        return;
    }
    apps_page::draw(page);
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
        p.pinned_checking.borrow_mut().remove(&id);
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
        // M49 D1, D3: the branch's newest commit, as the user.
        Kind::Flake => {
            let Some(f) = apps.flake(id).cloned() else {
                return failed("The app isn't installed any more.");
            };
            match crate::flake_ui::newest(source, &f).await {
                Ok(m) => crate::flake_ui::check_result(&f, &m),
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
        Kind::Tar => failed("Install a newer tar file to update this app."),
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
    let own = source.own_updaters(std::slice::from_ref(d));
    let known = gm_core::deb_update::Known {
        hand_list: hand,
        saved: &saved,
        own: &own,
    };
    let q = gm_core::deb_update::query(d, known);
    if q.is_none() {
        // Nobody looked, so it isn't "up to date" (M54 C).
        return Err("Gimbal doesn't know where to check this app for updates.".into());
    }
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
                    sha512: found.sha512.clone(),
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

/// One in-flight build per revision, shared by every row waiting on it
/// (M45 F5).
#[derive(Clone)]
enum BuildState {
    Building,
    Done(Result<String, String>),
}

type SharedBuild = Arc<(Mutex<BuildState>, Condvar)>;

static BUILDS: OnceLock<Mutex<HashMap<String, SharedBuild>>> = OnceLock::new();

fn shared_newest_text(
    key: &str,
    build: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    let map = BUILDS.get_or_init(|| Mutex::new(HashMap::new()));
    let (entry, owner) = {
        let mut m = map.lock().expect("newest builds");
        if let Some(e) = m.get(key) {
            (e.clone(), false)
        } else {
            let e: SharedBuild = Arc::new((Mutex::new(BuildState::Building), Condvar::new()));
            m.insert(key.to_string(), e.clone());
            (e, true)
        }
    };
    let (lock, cv) = &*entry;
    let mut state = lock.lock().expect("newest build state");
    if owner {
        drop(state);
        let result = build();
        let mut state = lock.lock().expect("newest build state");
        *state = BuildState::Done(result.clone());
        cv.notify_all();
        drop(state);
        map.lock().expect("newest builds").remove(key);
        result
    } else {
        loop {
            match &*state {
                BuildState::Done(r) => return r.clone(),
                BuildState::Building => {
                    state = cv.wait(state).expect("newest build wait");
                }
            }
        }
    }
}

/// The newest Gimbal OS's index (B4; M45 F5): from the installed system only
/// when the installed system **is** the newest; else the cached index for
/// the newest Gimbal OS commit, built once, or a plain reason it couldn't be
/// checked. Never falls back to the installed index when the newest is
/// unknown or its build failed.
async fn newest_index(source: &Source) -> Result<gm_core::nixindex::Index, String> {
    #[cfg(test)]
    NEWEST_INDEX_READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    match source {
        Source::Fake(dir) => {
            let newest_path = dir.join("newest-nixpkgs-apps.json");
            if newest_path.exists() {
                let text = std::fs::read_to_string(&newest_path)
                    .map_err(|e| format!("Couldn't read the newest app list: {e}."))?;
                return Ok(gm_core::nixindex::Index::parse(Some(&text)));
            }
            let installed_text =
                std::fs::read_to_string(dir.join("nixpkgs-apps.json")).unwrap_or_default();
            let installed = gm_core::nixindex::Index::parse(Some(&installed_text));
            let current = std::fs::read_to_string(dir.join("flake.lock"))
                .ok()
                .and_then(|t| gm_core::sysupdate::parse_lock(&t));
            let current_rev = current.as_ref().map(|c| c.rev.clone());
            let newest = crate::library_page::latest(source, current.as_ref()).await;
            match newest {
                crate::library_page::Latest::Known(rev)
                    if current_rev.as_deref() == Some(rev.as_str()) =>
                {
                    Ok(installed)
                }
                crate::library_page::Latest::Known(_) => {
                    Err("The newest Gimbal OS's app list isn't available here.".into())
                }
                crate::library_page::Latest::Failed(why) => Err(why),
                crate::library_page::Latest::Checking => {
                    Err("Couldn't check which Gimbal OS is the newest.".into())
                }
            }
        }
        Source::System => {
            if let Some(path) = std::env::var_os("GIMBAL_MANAGER_NEWEST_INDEX")
                && !path.is_empty()
            {
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("Couldn't read the newest app list: {e}."))?;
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
            let rev = match newest {
                crate::library_page::Latest::Known(rev) => rev,
                crate::library_page::Latest::Failed(why) => return Err(why),
                crate::library_page::Latest::Checking => {
                    return Err("Couldn't check which Gimbal OS is the newest.".into());
                }
            };
            if current_rev.as_deref() == Some(rev.as_str()) {
                return Ok(installed);
            }
            if current_rev.is_none() {
                return Err("Couldn't read this computer's Gimbal OS version.".into());
            }
            let cache = glib::user_cache_dir()
                .join("gimbal-manager")
                .join(format!("nixpkgs-apps-{rev}.json"));
            if let Ok(text) = std::fs::read_to_string(&cache) {
                return Ok(gm_core::nixindex::Index::parse(Some(&text)));
            }
            let Some(origin) = current.as_ref().and_then(|c| c.origin.clone()) else {
                return Err(
                    "This computer's Gimbal OS doesn't say where updates come from.".into(),
                );
            };
            let url = format!("{}#packages.x86_64-linux.nixpkgs-index", origin.at(&rev));
            let cache2 = cache.clone();
            let built = gio::spawn_blocking(move || {
                shared_newest_text(&url, || {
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
                        .map_err(|e| {
                            format!("Couldn't run the build of the newest app list: {e}.")
                        })?;
                    if !out.status.success() {
                        return Err(
                            "The newest Gimbal OS's app list couldn't be built.".to_string()
                        );
                    }
                    let store = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let text = std::fs::read_to_string(
                        Path::new(&store).join("share/gimbal/nixpkgs-apps.json"),
                    )
                    .map_err(|_| "The newest Gimbal OS's app list couldn't be read.".to_string())?;
                    if let Some(dir) = cache2.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&cache2, &text);
                    Ok(text)
                })
            })
            .await
            .unwrap_or_else(|_| Err("The newest Gimbal OS's app list couldn't be built.".into()));
            built.map(|text| gm_core::nixindex::Index::parse(Some(&text)))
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
        // M49: built as the user first, then installed (flake_ui).
        Kind::Flake => {
            let _ = (to, next);
            return crate::flake_ui::update(page, &id);
        }
        Kind::Nix | Kind::Recipe | Kind::Translated => {
            let Some(next) = next.or_else(|| page.pinned.borrow().get(&id).cloned()) else {
                apps_page::set_note(
                    page,
                    "Gimbal doesn't know which package set to use for this update.",
                    true,
                );
                return;
            };
            let version = if next.version.is_empty() {
                to
            } else {
                next.version
            };
            Job::UpdatePinned {
                id,
                name,
                rev: next.rev,
                nar_hash: next.nar_hash,
                version,
            }
        }
        Kind::Tar => return,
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

/// Updates the saved switch choice to match reality (a failed pin puts the
/// switch back on; a failed unpin puts it back off).
fn set_choice(page: &Rc<AppsPage>, id: &str, on: bool) {
    let mut auto = page.auto.borrow_mut();
    auto.set(id, on);
    let path = page.source.auto_update_path();
    if let Err(e) = gm_system::auto_update::write_whole(&path, &auto.to_json()) {
        apps_page::set_note(page, &e, true);
    }
}

/// The tests' fake pin failure list: `pin-fail` lines of `id` or
/// `id<TAB>reason in plain words`.
fn fake_pin_failures(dir: &Path) -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(dir.join("pin-fail")).unwrap_or_default();
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (id, why) = line.split_once('\t').unwrap_or((
            line,
            "This computer's Gimbal OS setup doesn't name its package set.",
        ));
        out.insert(id.trim().to_string(), why.trim().to_string());
    }
    out
}

fn failed_phrase(pinned: bool, why: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    if pinned {
        format!("Couldn't pin it: {why}.")
    } else {
        format!("Couldn't unpin it: {why}.")
    }
}

/// Applies a finished pin request: switches for what failed go back to
/// what's true, the reason stays on the failed row, and the rows redraw.
fn finish_pins(page: &Rc<AppsPage>, wanted: &[(String, bool)], failed: Vec<(String, String)>) {
    let failed: BTreeMap<String, String> = failed.into_iter().collect();
    for (id, pinned) in wanted {
        page.pins_in_flight.borrow_mut().remove(id);
        if let Some(why) = failed.get(id) {
            let phrase = failed_phrase(*pinned, why);
            page.pin_errors.borrow_mut().insert(id.clone(), phrase);
            set_choice(page, id, *pinned);
        } else {
            page.pin_errors.borrow_mut().remove(id);
        }
    }
    if matches!(page.source, Source::System) {
        refresh(page);
    }
    apps_page::draw(page);
}

/// Pins or unpins a system app through gimbald (or the tests' stand-in),
/// and masks/unmasks a Flatpak in its own installation (system Flatpaks
/// through gimbald's SetPinned, user ones with `flatpak mask --user`).
pub fn set_pin_side_effect(page: &Rc<AppsPage>, kind: Switch, id: &str, pinned: bool) {
    match kind {
        // M49: a flake app is locked to its commit already; pinning only
        // stops the weekly run and Check for updates from moving it.
        Switch::Flake => {}
        Switch::Flatpak => {
            let source = page.source.clone();
            let flatpaks = page.flatpaks.borrow().clone();
            let Some(app) = flatpaks.into_iter().find(|f| f.id == id) else {
                return;
            };
            page.pins_in_flight.borrow_mut().insert(id.to_string());
            page.pin_errors.borrow_mut().remove(id);
            let p0 = page.clone();
            glib::idle_add_local_once(move || apps_page::draw(&p0));
            let p = page.clone();
            let id = id.to_string();
            glib::spawn_future_local(async move {
                let slow = matches!(&source, Source::Fake(dir) if dir.join("pin-slow").exists());
                if slow {
                    glib::timeout_future(std::time::Duration::from_millis(150)).await;
                }
                let fake_fail = match &source {
                    Source::Fake(dir) => fake_pin_failures(dir).get(&id).cloned(),
                    Source::System => None,
                };
                let r: Result<(), String> = if let Some(why) = fake_fail {
                    Err(why)
                } else if matches!(source, Source::System)
                    && app.installation == Installation::System
                {
                    let action = if pinned {
                        "mask-flatpak"
                    } else {
                        "unmask-flatpak"
                    };
                    let reply: Result<(), String> = async {
                        let client = gm_system::Client::system().await?;
                        let reply = client
                            .set_pinned_actions(&[(id.clone(), action.to_string())], |_| {})
                            .await?;
                        if let Some((_, why)) = reply
                            .failed
                            .into_iter()
                            .find(|(failed_id, _)| failed_id == &id)
                        {
                            return Err(why);
                        }
                        if !reply.outcome.ok {
                            return Err(reply.outcome.message);
                        }
                        Ok(())
                    }
                    .await;
                    reply
                } else {
                    let flatpak = crate::flatpak_ui::flatpak_for(&source);
                    async {
                        // F2: read the masks first; only change what differs.
                        let current = gio::spawn_blocking({
                            let f = flatpak.clone();
                            move || f.masks(app.installation)
                        })
                        .await
                        .unwrap_or_else(|_| Err("Reading Flatpak's masks failed.".into()))?;
                        if current.contains(&id) == pinned {
                            return Ok(());
                        }
                        if pinned {
                            flatpak.mask(&app).await
                        } else {
                            flatpak.unmask(&app).await
                        }
                    }
                    .await
                };
                p.pins_in_flight.borrow_mut().remove(&id);
                match r {
                    Ok(()) => {
                        p.flatpak_masks
                            .borrow_mut()
                            .set(app.installation, &id, pinned);
                        p.pin_errors.borrow_mut().remove(&id);
                    }
                    Err(why) => {
                        p.pin_errors
                            .borrow_mut()
                            .insert(id.clone(), failed_phrase(pinned, &why));
                        set_choice(&p, &id, pinned);
                    }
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
/// for the real system; the stand-in's file for the tests. Every app it can
/// be done for is pinned; failures put just those switches back (M45 F3).
pub fn set_system_pins(page: &Rc<AppsPage>, wanted: &[(String, bool)]) {
    if wanted.is_empty() {
        return;
    }
    {
        let mut in_flight = page.pins_in_flight.borrow_mut();
        let mut errors = page.pin_errors.borrow_mut();
        for (id, _) in wanted {
            in_flight.insert(id.clone());
            errors.remove(id);
        }
    }
    let p0 = page.clone();
    glib::idle_add_local_once(move || apps_page::draw(&p0));
    match &page.source {
        Source::Fake(dir) => {
            let dir = dir.clone();
            let wanted = wanted.to_vec();
            let p = page.clone();
            glib::spawn_future_local(async move {
                if dir.join("pin-slow").exists() {
                    glib::timeout_future(std::time::Duration::from_millis(150)).await;
                }
                let apps = p.apps.borrow().clone();
                let index = p.source.index();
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
                let held = gm_core::versions::parse_held(
                    std::fs::read_to_string(dir.join(gm_core::versions::HELD_FILE))
                        .ok()
                        .as_deref(),
                );
                let fails = fake_pin_failures(&dir);
                let path = p.source.pinned_path();
                let text = std::fs::read_to_string(&path).ok();
                let mut pinned = pin::parse(text.as_deref());
                let mut failed: Vec<(String, String)> = Vec::new();
                for (id, on) in &wanted {
                    if let Some(why) = fails.get(id) {
                        failed.push((id.clone(), why.clone()));
                        continue;
                    }
                    if *on {
                        match pin::entry_for(&apps, &index, &inputs, &held, id) {
                            Ok(entry) => {
                                pinned.insert(id.clone(), entry);
                            }
                            Err(why) => failed.push((id.clone(), why)),
                        }
                    } else {
                        pinned.remove(id);
                    }
                }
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
                    p.pinned.replace(pinned);
                } else if let Err(e) = std::fs::write(&path, text) {
                    apps_page::set_note(&p, &format!("Couldn't save the pinned apps: {e}"), true);
                    for (id, _) in &wanted {
                        failed.push((id.clone(), format!("Couldn't save the pinned apps: {e}")));
                    }
                } else {
                    p.pinned.replace(pinned);
                }
                finish_pins(&p, &wanted, failed);
            });
        }
        Source::System => {
            let wanted = wanted.to_vec();
            let p = page.clone();
            glib::spawn_future_local(async move {
                let mut failed: Vec<(String, String)> = Vec::new();
                match gm_system::Client::system().await {
                    Ok(client) => {
                        let actions: Vec<(String, String)> = wanted
                            .iter()
                            .map(|(id, on)| {
                                (id.clone(), if *on { "pin" } else { "unpin" }.to_string())
                            })
                            .collect();
                        match client.set_pinned_actions(&actions, |_| {}).await {
                            Ok(reply) => {
                                if !reply.outcome.ok && reply.failed.is_empty() {
                                    for (id, _) in &wanted {
                                        failed.push((id.clone(), reply.outcome.message.clone()));
                                    }
                                } else {
                                    failed = reply.failed;
                                }
                            }
                            Err(e) => {
                                for (id, _) in &wanted {
                                    failed.push((id.clone(), e.clone()));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        for (id, _) in &wanted {
                            failed.push((id.clone(), e.clone()));
                        }
                    }
                }
                finish_pins(&p, &wanted, failed);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn one_build_per_revision_is_shared_by_every_row_waiting_on_it() {
        let key = format!("shared-build-test-{}", std::process::id());
        let builds = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
        let count = builds.clone();
        let k = key.clone();
        let first = std::thread::spawn(move || {
            shared_newest_text(&k, || {
                count.fetch_add(1, Ordering::SeqCst);
                let _ = started_tx.send(());
                std::thread::sleep(std::time::Duration::from_millis(150));
                Ok("the newest index".to_string())
            })
        });
        started_rx.recv().unwrap();
        let count2 = builds.clone();
        let k2 = key;
        let second = std::thread::spawn(move || {
            shared_newest_text(&k2, || {
                count2.fetch_add(1, Ordering::SeqCst);
                Ok("a second build".to_string())
            })
        });
        let a = first.join().unwrap().unwrap();
        let b = second.join().unwrap().unwrap();
        assert_eq!(a, "the newest index");
        assert_eq!(b, "the newest index", "the waiting row shares the result");
        assert_eq!(
            builds.load(Ordering::SeqCst),
            1,
            "one nix build for one revision"
        );
    }
}
