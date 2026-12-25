// SPDX-License-Identifier: GPL-3.0-or-later
//! The Wi-Fi page against gm-network's fake NetworkManager, on a private
//! display (scripts/headless.sh). Nothing here touches the real Wi-Fi.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gm_network::Source;
use gm_network::fake::{PASSWORD, USER};

use crate::wifi_page::{self, WifiPage};
use crate::window::{self, Ui};

fn fake_file(name: &str, text: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "gimbal-manager-test-{name}-{}-{unique}",
        std::process::id()
    ));
    std::fs::write(&path, text).unwrap();
    path
}

fn settle(what: &str, mut done: impl FnMut() -> bool) {
    let ctx = glib::MainContext::default();
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}"
        );
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A window on the fake, with the first read done.
fn window(name: &str, text: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, path, _) = window_with_apps(name, text);
    (ui, path)
}

/// The same, also returning the Apps tab's fake folder.
fn window_with_apps(name: &str, text: &str) -> (Rc<Ui>, PathBuf, PathBuf) {
    window_with_apps_then(name, text, |_| {})
}

/// The same, with `setup` run on the Apps tab's folder before the window
/// is built (the Flatpak stand-in must be there for its monitors).
fn window_with_apps_then(
    name: &str,
    text: &str,
    setup: impl FnOnce(&std::path::Path),
) -> (Rc<Ui>, PathBuf, PathBuf) {
    // No animations: page transitions finish at once and do not depend on
    // the private headless display's frame timing.
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(false);
    }
    let path = fake_file(name, text);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let app = adw::Application::builder()
        .application_id(format!(
            "io.github.kcanady21.GimbalManager.Test.Run{unique}"
        ))
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let apps_dir = fake_file(&format!("{name}-apps-dir"), "");
    let _ = std::fs::remove_file(&apps_dir);
    std::fs::create_dir_all(&apps_dir).unwrap();
    setup(&apps_dir);
    let ui = window::build(
        &app,
        Source::Fake(path.clone()),
        crate::apps_page::Source::Fake(apps_dir),
    );
    ui.window.present();
    settle("the first read", || ui.wifi.model.borrow().wifi.is_some());
    let apps_dir = match &ui.apps.source {
        crate::apps_page::Source::Fake(dir) => dir.clone(),
        crate::apps_page::Source::System => unreachable!(),
    };
    (ui, path, apps_dir)
}

fn rows(list: &gtk::ListBox) -> Vec<adw::ActionRow> {
    let mut out = Vec::new();
    let mut child = list.first_child();
    while let Some(c) = child {
        if let Ok(row) = c.clone().downcast::<adw::ActionRow>() {
            out.push(row);
        }
        child = c.next_sibling();
    }
    out
}

fn titles(list: &gtk::ListBox) -> Vec<String> {
    rows(list).iter().map(|r| r.title().to_string()).collect()
}

fn row(page: &WifiPage, name: &str) -> adw::ActionRow {
    rows(&page.networks)
        .into_iter()
        .find(|r| r.title() == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn note(page: &WifiPage) -> String {
    if page.note.is_visible() {
        page.note.label().to_string()
    } else {
        String::new()
    }
}

/// Waits until a join or a refresh has finished and the page is redrawn.
fn idle(page: &Rc<WifiPage>) {
    settle("the page to settle", || !page.model.borrow().busy);
    wifi_page::refresh(page, false);
    settle("the refresh", || {
        let m = page.model.borrow();
        !m.busy && m.wifi.is_some()
    });
    // One more turn for the redraw after the refresh.
    for _ in 0..20 {
        glib::MainContext::default().iteration(false);
    }
}

#[gtk::test]
fn the_page_lists_networks_connected_first_then_strongest() {
    let (ui, _) = window(
        "list",
        "ap|Cafe|80|open|0\nap|eduroam|60|enterprise|0\nap|Home|30|psk|1\nap|Neighbour|90|wep|0\nsaved|Airport|open|1\n",
    );
    let page = &ui.wifi;
    assert_eq!(
        titles(&page.networks),
        ["Home", "Neighbour", "Cafe", "eduroam"]
    );
    assert_eq!(row(page, "Home").subtitle().unwrap(), "Connected");
    assert_eq!(
        row(page, "eduroam").subtitle().unwrap(),
        "School or work login"
    );
    assert!(
        !row(page, "Neighbour").is_activatable(),
        "WEP can't be joined"
    );
    assert!(!row(page, "Home").is_activatable(), "already connected");
    assert!(page.saved_group.is_visible());
    assert_eq!(titles(&page.saved_list), ["Airport"]);
    assert!(page.switch.is_active());
    assert_eq!(ui.tabs.visible_child_name().unwrap(), "settings");
}

#[gtk::test]
fn a_wrong_password_says_so_and_the_right_one_connects_and_saves() {
    let (ui, path) = window("psk", "ap|Home|70|psk|0\n");
    let page = &ui.wifi;
    row(page, "Home").emit_activate();
    let form = page.simple.borrow().clone().expect("the password dialog");
    form.password.set_text("short");
    assert!(!form.dialog.is_response_enabled("connect"));
    form.password.set_text("wrong horse");
    assert!(form.dialog.is_response_enabled("connect"));
    form.dialog.emit_by_name::<()>("response", &[&"connect"]);
    assert_eq!(form.password.text(), "", "the dialog forgets the password");
    idle(page);
    assert_eq!(
        note(page),
        "Couldn't connect to “Home”. Check the password and try again."
    );
    assert!(page.note.has_css_class("error"));

    row(page, "Home").emit_activate();
    let form = page.simple.borrow().clone().unwrap();
    form.password.set_text(PASSWORD);
    form.dialog.emit_by_name::<()>("response", &[&"connect"]);
    idle(page);
    assert_eq!(note(page), "Connected to “Home”.");
    assert_eq!(row(page, "Home").subtitle().unwrap(), "Connected");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("saved|Home|psk|1")
    );
}

#[gtk::test]
fn the_eduroam_form_fills_in_the_school_and_signs_in() {
    let (ui, path) = window("eduroam", "ap|eduroam|70|enterprise|0\n");
    let page = &ui.wifi;
    row(page, "eduroam").emit_activate();
    let form = page.enterprise.borrow().clone().expect("the eduroam form");
    assert!(!form.dialog.is_response_enabled("connect"));
    form.user.set_text("bob@school.edu");
    form.password.set_text(PASSWORD);
    assert!(form.dialog.is_response_enabled("connect"));
    assert!(form.hint.is_visible());
    let hint = form.hint.label();
    assert!(hint.contains("anonymous@school.edu") && hint.contains("belongs to school.edu"));
    assert!(!form.problem.is_visible());

    // Without a domain, the system-certificate check needs one typed in.
    form.user.set_text("bob");
    assert!(!form.dialog.is_response_enabled("connect"));
    assert!(form.problem.label().contains("server domain"));
    form.domain.set_text("school.edu");
    assert!(form.dialog.is_response_enabled("connect"));

    // "Don't check" warns; a certificate file must be chosen first.
    form.ca.set_selected(2);
    assert!(form.warning.is_visible());
    form.ca.set_selected(1);
    assert!(form.cert_row.is_visible() && !form.dialog.is_response_enabled("connect"));
    form.set_certificate("school-ca.pem", b"not a certificate");
    assert!(!form.dialog.is_response_enabled("connect"));
    form.set_certificate("school-ca.der", &[0x30, 0x03, 0x02, 0x01, 0x05]);
    assert!(form.dialog.is_response_enabled("connect"));
    assert_eq!(form.cert_row.subtitle().unwrap(), "school-ca.der");
    form.ca.set_selected(0);

    // The fake knows only ada: bob is refused with the sign-in message.
    form.dialog.emit_by_name::<()>("response", &[&"connect"]);
    idle(page);
    assert!(note(page).starts_with("Couldn't sign in to “eduroam”."));

    row(page, "eduroam").emit_activate();
    let form = page.enterprise.borrow().clone().unwrap();
    form.user.set_text(USER);
    form.password.set_text(PASSWORD);
    form.dialog.emit_by_name::<()>("response", &[&"connect"]);
    idle(page);
    assert_eq!(note(page), "Connected to “eduroam”.");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("saved|eduroam|enterprise|1")
    );
}

#[gtk::test]
fn a_saved_network_rejoins_without_asking_and_can_be_forgotten() {
    let (ui, path) = window(
        "saved",
        "ap|Home|70|psk|0\nap|Cafe|80|open|1\nsaved|Home|psk|1\nsaved|Old|psk|1\n",
    );
    let page = &ui.wifi;
    assert_eq!(row(page, "Home").subtitle().unwrap(), "Saved");
    row(page, "Home").emit_activate();
    assert!(page.simple.borrow().is_none(), "no password asked");
    idle(page);
    assert_eq!(note(page), "Connected to “Home”.");

    let saved = |name: &str| {
        let state = page.model.borrow().wifi.clone().unwrap();
        state
            .lists
            .in_range
            .iter()
            .filter_map(|n| n.saved.clone())
            .chain(state.lists.out_of_range.iter().cloned())
            .find(|s| s.name() == name)
            .unwrap()
    };
    wifi_page::set_autoconnect(page, &saved("Home"), false);
    idle(page);
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("saved|Home|psk|0")
    );

    wifi_page::forget(page, &saved("Old"));
    idle(page);
    assert!(!page.saved_group.is_visible());
    assert_eq!(note(page), "Forgot “Old”.");
}

#[gtk::test]
fn wifi_switches_off_and_on() {
    let (ui, _) = window("switch", "ap|Cafe|80|open|0\n");
    let page = &ui.wifi;
    page.switch.set_active(false);
    settle("Wi-Fi off", || {
        page.model
            .borrow()
            .wifi
            .as_ref()
            .is_some_and(|s| !s.enabled)
    });
    idle(page);
    assert_eq!(note(page), "Wi-Fi is off.");
    assert!(!page.networks.is_visible());
    page.switch.set_active(true);
    settle("Wi-Fi on", || {
        page.model.borrow().wifi.as_ref().is_some_and(|s| s.enabled)
    });
    idle(page);
    assert_eq!(titles(&page.networks), ["Cafe"]);
}

#[gtk::test]
fn a_hidden_network_by_name() {
    let (ui, _) = window("hidden", "ap|Lab|50|psk|0\n");
    let page = &ui.wifi;
    page.hidden.emit_clicked();
    let form = page.simple.borrow().clone().expect("the hidden dialog");
    let name = form.name.clone().unwrap();
    assert!(!form.dialog.is_response_enabled("connect"));
    name.set_text("Nowhere");
    form.password.set_text(PASSWORD);
    assert!(form.dialog.is_response_enabled("connect"));
    form.dialog.emit_by_name::<()>("response", &[&"connect"]);
    idle(page);
    assert_eq!(
        note(page),
        "Couldn't find “Nowhere”. Check the name, and that the network is in range."
    );

    // School login: the name goes on to the eduroam form.
    page.hidden.emit_clicked();
    let form = page.simple.borrow().clone().unwrap();
    form.name.clone().unwrap().set_text("Lab");
    form.security.clone().unwrap().set_selected(3);
    assert!(!form.password.is_visible());
    form.dialog.emit_by_name::<()>("response", &[&"connect"]);
    let eap = page.enterprise.borrow().clone().expect("the eduroam form");
    assert_eq!(eap.dialog.heading().unwrap(), "Sign in to “Lab”");
}

#[gtk::test]
fn no_wifi_card_points_at_the_cable() {
    let (ui, _) = window("nodev", "no-device\n");
    let page = &ui.wifi;
    assert!(note(page).starts_with("This computer has no Wi-Fi card."));
    assert!(!page.switch.is_sensitive());
    assert!(!page.hidden.is_visible());
}

// ---- The Apps tab -------------------------------------------------------

/// A real `.deb`, built with dpkg-deb.
fn deb(dir: &std::path::Path, package: &str, version: &str, arch: &str, postinst: bool) -> PathBuf {
    let root = dir.join(format!("build-{package}-{version}-{arch}"));
    std::fs::create_dir_all(root.join("DEBIAN")).unwrap();
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::write(
        root.join("DEBIAN/control"),
        format!(
            "Package: {package}\nVersion: {version}\nArchitecture: {arch}\nMaintainer: Test Vendor <t@example.com>\nDescription: {package} for tests\n A test package.\n"
        ),
    )
    .unwrap();
    if postinst {
        let script = root.join("DEBIAN/postinst");
        std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        std::process::Command::new("chmod")
            .arg("755")
            .arg(&script)
            .status()
            .unwrap();
    }
    std::fs::write(root.join("usr/bin").join(package), "#!/bin/sh\n").unwrap();
    // The launcher name a finished install says (not the summary).
    std::fs::create_dir_all(root.join("usr/share/applications")).unwrap();
    std::fs::write(
        root.join("usr/share/applications")
            .join(format!("{package}.desktop")),
        format!("[Desktop Entry]\nType=Application\nName=Test {package}\nExec={package}\n"),
    )
    .unwrap();
    let out = dir.join(format!("{package}_{version}_{arch}.deb"));
    let ok = std::process::Command::new("dpkg-deb")
        .args(["--build", "--root-owner-group"])
        .arg(&root)
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok);
    out
}

const INDEX: &str = r#"{"version":1,"apps":{"code":{"attr":"vscode","name":"Visual Studio Code","version":"1.95.3","description":"Code editor","unfree":true}}}"#;

fn preview(ui: &Ui, path: &std::path::Path) -> Rc<crate::apps_page::PreviewForm> {
    crate::apps_page::open_deb(&ui.apps, path);
    settle("the preview", || ui.apps.preview.borrow().is_some());
    ui.apps.preview.borrow().clone().unwrap()
}

/// Waits for a change to end. One that worked closes its dialog; one that
/// failed keeps it open, with Close.
fn finish(ui: &Ui) -> gm_system::Outcome {
    settle("the job", || ui.apps.last_outcome.borrow().is_some());
    let outcome = ui.apps.last_outcome.borrow().clone().unwrap();
    if outcome.ok {
        settle("the dialog to close", || {
            ui.apps.progress.borrow().is_none()
        });
    } else {
        let form = ui.apps.progress.borrow().clone().unwrap();
        assert!(form.dialog.is_response_enabled("close"));
        assert_eq!(form.outcome.borrow().as_ref(), Some(&outcome));
    }
    // The list is read again after every job.
    for _ in 0..20 {
        glib::MainContext::default().iteration(false);
    }
    outcome
}

fn app_titles(ui: &Ui) -> Vec<String> {
    rows(&ui.apps.list)
        .iter()
        .map(|r| r.title().to_string())
        .collect()
}

#[gtk::test]
fn a_deb_previews_with_the_trust_note_and_installs() {
    let (ui, _, dir) = window_with_apps("apps-deb", "no-device\n");
    assert!(ui.apps.empty.is_visible());
    assert!(!ui.apps.list.is_visible());
    let file = deb(&dir, "hello-app", "2.0", "amd64", true);
    let form = preview(&ui, &file);
    assert_eq!(
        form.dialog.heading().unwrap(),
        "Install “hello-app for tests”?"
    );
    assert!(form.nix.is_none() && form.use_nix.is_none());
    assert_eq!(form.preview.scripts, ["postinst"]);
    // M50: the .deb waits for its check.
    settle("the screener's check", || form.screen.borrow().is_some());
    assert!(form.dialog.is_response_enabled("install"));
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(app_titles(&ui), ["hello-app for tests"]);
    assert!(ui.apps.list.is_visible() && !ui.apps.empty.is_visible());
    assert_eq!(
        rows(&ui.apps.list)[0].subtitle().unwrap(),
        "2.0 · from Test Vendor · .deb · Can't be checked for updates",
        "nobody knows where Test Vendor publishes (M54)"
    );
    assert_eq!(
        ui.apps.note.label(),
        "Test hello-app is installed. Find it in your apps."
    );
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Test hello-app is installed. Find it in your apps."
    );
}

#[gtk::test]
fn the_nixos_version_is_offered_first_with_the_comparison() {
    let (ui, _, dir) = window_with_apps("apps-nix", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), INDEX).unwrap();
    // The list's one-row-per-app grouping (P5c, G12) reads the index too.
    ui.apps.search.index.replace(None);
    crate::search_ui::rebuild(&ui.apps);
    settle("the search index", || {
        ui.apps.search.index.borrow().is_some()
    });
    let file = deb(&dir, "code", "1.96.0-1700000", "amd64", false);
    let form = preview(&ui, &file);
    assert_eq!(
        form.dialog.heading().unwrap(),
        "“Visual Studio Code” is also available from NixOS"
    );
    assert!(
        form.use_nix.as_ref().unwrap().is_active(),
        "NixOS is the default"
    );
    assert_eq!(
        form.comparison.as_ref().unwrap().label(),
        "The .deb is newer."
    );
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    assert_eq!(app_titles(&ui), ["Visual Studio Code"]);
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Visual Studio Code is installed."
    );
    assert_eq!(rows(&ui.apps.list)[0].subtitle().unwrap(), "NixOS version");

    // Choosing the .deb instead installs the .deb.
    let form = preview(&ui, &file);
    form.use_deb.as_ref().unwrap().set_active(true);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    // The same app both ways: one row naming both (P5c, G12).
    assert_eq!(app_titles(&ui), ["Visual Studio Code"]);
    assert_eq!(rows(&ui.apps.list)[0].subtitle().unwrap(), "NixOS and .deb");
}

#[gtk::test]
fn a_deb_for_another_computer_can_still_take_the_nixos_version() {
    let (ui, _, dir) = window_with_apps("apps-arm", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), INDEX).unwrap();
    let other = deb(&dir, "other-app", "1", "arm64", false);
    let form = preview(&ui, &other);
    assert!(form.preview.problem.as_ref().unwrap().contains("arm64"));
    assert!(!form.dialog.is_response_enabled("install"));
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    let code = deb(&dir, "code", "1", "arm64", false);
    let form = preview(&ui, &code);
    assert!(
        form.dialog.is_response_enabled("install"),
        "the NixOS version still works"
    );
    form.use_deb.as_ref().unwrap().set_active(true);
    assert!(!form.dialog.is_response_enabled("install"));
}

#[gtk::test]
fn a_failed_install_says_so_and_opens_the_details() {
    let (ui, _, dir) = window_with_apps("apps-broken", "no-device\n");
    let file = deb(&dir, "broken", "1", "amd64", false);
    let form = preview(&ui, &file);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    let progress = ui.apps.progress.borrow().clone().unwrap();
    assert!(progress.details.is_expanded());
    assert!(progress.stage.has_css_class("error"));
    let log = progress
        .log
        .text(&progress.log.start_iter(), &progress.log.end_iter(), false);
    assert!(log.contains("building '/nix/store/fake-system.drv'"));
    assert!(ui.apps.note.has_css_class("error"));
    assert!(ui.apps.empty.is_visible());
    assert!(
        ui.apps.last_toast.borrow().is_empty(),
        "no toast for a failure"
    );
    assert!(progress.dialog.is_mapped(), "the dialog stays open");
}

#[gtk::test]
fn removing_an_app_takes_it_off_the_list() {
    let (ui, _, dir) = window_with_apps("apps-remove", "no-device\n");
    let file = deb(&dir, "hello-app", "1", "amd64", false);
    let form = preview(&ui, &file);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let mut button = None;
    let mut child = ui.apps.list.first_child();
    // The Remove button is found by name inside the row.
    fn find(w: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
        if w.widget_name() == name {
            return Some(w.clone());
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            if let Some(found) = find(&x, name) {
                return Some(found);
            }
            c = x.next_sibling();
        }
        None
    }
    while let Some(c) = child {
        button = button.or_else(|| find(&c, "remove-hello-app"));
        child = c.next_sibling();
    }
    assert!(button.is_some(), "a Remove button per app");
    crate::apps_page::run(&ui.apps, crate::apps_page::Job::Remove("hello-app".into()));
    assert!(finish(&ui).ok);
    assert!(app_titles(&ui).is_empty());
    assert!(ui.apps.empty.is_visible());
}

#[gtk::test]
fn the_window_has_settings_store_library_and_ai_tabs() {
    let (ui, _, _) = window_with_apps("tabs", "no-device\n");
    let names: Vec<String> = (0..ui.tabs.pages().n_items())
        .filter_map(|i| ui.tabs.pages().item(i).and_downcast::<adw::ViewStackPage>())
        .filter_map(|p| p.name().map(|n| n.to_string()))
        .collect();
    // AI1: the AI tab after the Library.
    assert_eq!(names, ["settings", "store", "library", "ai"]);
}

// ---- Install commands (P6a) -----------------------------------------------

const COMMAND_INDEX: &str = r#"{"version":1,"apps":{},"commands":{
  "claude.ai/install.sh":{"attr":"claude-code","name":"Claude Code","version":"2.1.331","unfree":true,"selfUpdating":true},
  "dl.brave.com/install.sh":{"attr":"brave","name":"Brave","version":"1.100.59","vars":{"FLAVOR":"browser","CHANNEL":"release"},"distro":"ubuntu"},
  "dl.brave.com/install.sh FLAVOR=origin":{"attr":"brave-origin","name":"Brave Origin","version":"1.100.59","vars":{"FLAVOR":"browser","CHANNEL":"release"},"distro":"ubuntu"}}}"#;

fn command_dialog(ui: &Ui, text: &str) {
    ui.apps.from_command.emit_clicked();
    let form = ui
        .apps
        .command
        .borrow()
        .clone()
        .expect("the command dialog");
    assert!(
        !form.dialog.is_response_enabled("check"),
        "nothing pasted yet"
    );
    // M48 E1: any command can be checked, with or without a link; blank
    // text and a lone comment can't.
    form.entry.set_text("   ");
    assert!(!form.dialog.is_response_enabled("check"));
    form.entry.set_text("# a note");
    assert!(!form.dialog.is_response_enabled("check"));
    form.entry.set_text("bash install.sh");
    assert!(form.dialog.is_response_enabled("check"));
    form.entry.set_text(text);
    assert!(form.dialog.is_response_enabled("check"));
    form.dialog.emit_by_name::<()>("response", &[&"check"]);
}

#[gtk::test]
fn a_known_installer_offers_its_nixos_version() {
    let (ui, _, dir) = window_with_apps("cmd-known", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), COMMAND_INDEX).unwrap();
    command_dialog(&ui, "curl -fsSL https://claude.ai/install.sh | bash");
    let choice = ui
        .apps
        .command_choice
        .borrow()
        .clone()
        .expect("the choice screen");
    assert_eq!(
        choice.dialog.heading().unwrap(),
        "“Claude Code” is available from NixOS"
    );
    assert_eq!(choice.key, "claude.ai/install.sh");
    assert!(choice.use_nix.is_active());
    // The vendor's installer goes to the sandbox first.
    choice.use_vendor.set_active(true);
    assert_eq!(choice.dialog.response_label("install"), "Continue");
    choice.use_nix.set_active(true);
    assert_eq!(choice.dialog.response_label("install"), "Install");
    choice.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    assert_eq!(app_titles(&ui), ["Claude Code"]);
    let apps = gm_system::installed(&dir).unwrap();
    assert_eq!(
        apps.nix("claude-code").unwrap().instead_of,
        "claude.ai/install.sh"
    );
}

#[gtk::test]
fn brave_origin_s_command_offers_the_nixos_brave_origin() {
    let (ui, _, dir) = window_with_apps("cmd-brave", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), COMMAND_INDEX).unwrap();
    // The command from brave.com/origin/linux: Brave's script, FLAVOR=origin.
    command_dialog(
        &ui,
        "curl -fsS https://dl.brave.com/install.sh | FLAVOR=origin sh",
    );
    let choice = ui
        .apps
        .command_choice
        .borrow()
        .clone()
        .expect("the choice screen");
    assert_eq!(
        choice.dialog.heading().unwrap(),
        "“Brave Origin” is available from NixOS"
    );
    assert_eq!(choice.key, "dl.brave.com/install.sh FLAVOR=origin");
    let vendor = choice.vendor_row.subtitle().unwrap();
    assert!(vendor.contains("package source for Ubuntu"), "{vendor}");
    assert!(!vendor.contains("FLAVOR"), "{vendor}");
    choice.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    assert_eq!(app_titles(&ui), ["Brave Origin"]);
    assert_eq!(*ui.apps.last_toast.borrow(), "Brave Origin is installed.");
    let apps = gm_system::installed(&dir).unwrap();
    assert_eq!(
        apps.nix("brave-origin").unwrap().instead_of,
        "dl.brave.com/install.sh FLAVOR=origin"
    );
}

/// What the fake sandbox run leaves: a command, a link to it, a shell
/// line, a cache file, and the record of a sudo line and a download.
fn sandbox_fixture(dir: &std::path::Path) {
    sandbox_fixture_with(
        dir,
        "download\x1fdownload-1\x1fcurl\x1f-fsSL\x1fhttps://demo.example/install.sh\nroot\x1fsudo\x1fapt-get\x1finstall\x1f-y\x1flibfoo\nmissing\x1fapt-get\n",
    );
}

fn sandbox_fixture_with(dir: &std::path::Path, events: &str) {
    let fx = dir.join("sandbox-fixture");
    let home = fx.join("home");
    std::fs::create_dir_all(home.join(".demo/bin")).unwrap();
    std::fs::create_dir_all(home.join(".local/bin")).unwrap();
    std::fs::create_dir_all(home.join(".cache")).unwrap();
    let demo = home.join(".demo/bin/demo");
    gm_system::write_script(&demo, "#!/bin/sh\necho demo\n").unwrap();
    std::os::unix::fs::symlink(
        dir.join("home/.demo/bin/demo"),
        home.join(".local/bin/demo"),
    )
    .unwrap();
    std::fs::write(home.join(".cache/junk"), "x").unwrap();
    std::fs::write(
        home.join(".bashrc"),
        "export PATH=\"$HOME/.demo/bin:$PATH\"\n",
    )
    .unwrap();
    std::fs::write(fx.join("events"), events).unwrap();
    std::fs::write(fx.join("trace"), "+ . /etc/os-release\n+ uname -m\n").unwrap();
    std::fs::write(fx.join("output"), "Installing demo...\nDone.\n").unwrap();
    // The real home already has a .bashrc.
    std::fs::create_dir_all(dir.join("home")).unwrap();
    std::fs::write(dir.join("home/.bashrc"), "alias ll='ls -l'\n").unwrap();
}

fn review(ui: &Ui) -> Rc<crate::sandbox_ui::ReviewForm> {
    settle("the review", || ui.apps.review.borrow().is_some());
    ui.apps.review.borrow().clone().unwrap()
}

fn home_titles(ui: &Ui) -> Vec<String> {
    rows(&ui.apps.home_list)
        .iter()
        .map(|r| r.title().to_string())
        .collect()
}

#[gtk::test]
fn choosing_the_vendors_installer_runs_the_sandbox() {
    let (ui, _, dir) = window_with_apps("cmd-vendor", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), COMMAND_INDEX).unwrap();
    sandbox_fixture(&dir);
    command_dialog(&ui, "curl -fsSL https://claude.ai/install.sh | bash");
    let choice = ui.apps.command_choice.borrow().clone().unwrap();
    choice.use_vendor.set_active(true);
    choice.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(ui.apps.progress.borrow().is_none(), "no rebuild");
    let form = review(&ui);
    assert_eq!(
        form.work.command,
        "curl -fsSL https://claude.ai/install.sh | bash"
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(!form.work.dir.exists(), "the run is deleted");
    assert!(gm_system::installed(&dir).unwrap().nixpkgs.is_empty());
    assert!(!dir.join("home/.demo").exists());
}

#[gtk::test]
fn an_unknown_installer_is_offered_the_sandbox_and_mentions_sudo() {
    let (ui, _, dir) = window_with_apps("cmd-unknown", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), COMMAND_INDEX).unwrap();
    command_dialog(&ui, "curl -sSL https://get.example.com | sudo sh");
    assert!(ui.apps.command_choice.borrow().is_none());
    let unknown = ui.apps.unknown.borrow().clone().expect("the sandbox offer");
    assert_eq!(
        unknown.heading().unwrap(),
        "Try this installer in a sandbox?"
    );
    assert!(unknown.body().contains("Nothing on your computer changes"));
    assert!(unknown.body().contains("This one uses sudo"));
    unknown.emit_by_name::<()>("response", &[&"copy"]);
    assert_eq!(ui.apps.note.label(), "Copied the command.");
}

#[gtk::test]
fn a_sandbox_run_is_reviewed_installed_listed_and_removed() {
    let (ui, _, dir) = window_with_apps("sandbox", "no-device\n");
    sandbox_fixture(&dir);
    command_dialog(&ui, "curl -fsSL https://demo.example/install.sh | bash");
    let offer = ui.apps.unknown.borrow().clone().unwrap();
    offer.emit_by_name::<()>("response", &[&"sandbox"]);
    let form = review(&ui);
    // 0.39.2: every run's output is kept, named for the installer.
    let logs: Vec<_> = std::fs::read_dir(dir.join("sandbox-logs"))
        .expect("the sandbox log folder")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        logs.len() == 1 && logs[0].starts_with("installer-"),
        "{logs:?}"
    );
    assert_eq!(form.dialog.heading().unwrap(), "Install “demo”?");
    assert!(form.dialog.is_response_enabled("install"));
    let r = &form.report;
    assert_eq!(r.commands.len(), 2);
    assert_eq!(r.system_lines, ["sudo apt-get install -y libfoo"]);
    assert_eq!(r.missing, ["apt-get"]);
    assert_eq!(r.downloads[0].url, "https://demo.example/install.sh");
    assert_eq!(r.temporary, 1);
    // The .bashrc line is on, since the real home has a .bashrc.
    assert_eq!(form.shell.len(), 1);
    assert!(form.shell[0].is_active());
    assert!(!dir.join("home/.demo").exists(), "nothing installed yet");
    // As before M51: copied into the home folder.
    form.own_folder.set_active(false);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    settle("the install", || {
        ui.apps.note.label().starts_with("Installed")
    });
    assert_eq!(
        ui.apps.note.label(),
        "Installed demo in your home folder. Open a new terminal to use it."
    );
    assert!(!form.work.dir.exists(), "the run is deleted");
    let home = dir.join("home");
    assert!(home.join(".demo/bin/demo").is_file());
    assert!(home.join(".local/bin/demo").is_symlink());
    assert!(!home.join(".cache").exists());
    let rc = std::fs::read_to_string(home.join(".bashrc")).unwrap();
    assert!(
        rc.starts_with("alias ll='ls -l'\n") && rc.contains("# Added by Gimbal Manager for demo")
    );
    assert!(ui.apps.home_group.is_visible());
    assert_eq!(home_titles(&ui), ["demo"]);

    // Remove deletes exactly what was copied.
    std::fs::write(home.join(".demo/settings"), "mine").unwrap();
    let row = rows(&ui.apps.home_list).remove(0);
    find_button(row.upcast_ref(), "remove-home-demo")
        .expect("the Remove button")
        .emit_clicked();
    let confirm = ui.apps.remove_home.borrow().clone().unwrap();
    assert!(confirm.body().contains("its lines in ~/.bashrc"));
    confirm.emit_by_name::<()>("response", &[&"remove"]);
    assert_eq!(ui.apps.note.label(), "Removed demo.");
    assert!(!home.join(".demo/bin/demo").exists());
    assert!(!home.join(".local/bin/demo").exists());
    assert!(home.join(".demo/settings").exists());
    assert_eq!(
        std::fs::read_to_string(home.join(".bashrc")).unwrap(),
        "alias ll='ls -l'\n"
    );
    assert!(!ui.apps.home_group.is_visible());
}

/// M47: the review's name is the project's, can be changed, and is what's
/// recorded; a reinstall keeps its record; Rename changes only the name.
#[gtk::test]
fn the_review_names_the_app_and_the_library_renames_it() {
    let (ui, _, dir) = window_with_apps("m47-names", "no-device\n");
    sandbox_fixture(&dir);
    let places = ui.apps.source.places();
    let cmd = "curl -fsSL https://demo.example/install.sh | bash";
    let run = |name: &str| {
        command_dialog(&ui, cmd);
        let offer = ui.apps.unknown.borrow().clone().unwrap();
        offer.emit_by_name::<()>("response", &[&"sandbox"]);
        let form = review(&ui);
        assert_eq!(form.name_row.text(), "demo", "the project's name");
        assert_eq!(form.dialog.heading().unwrap(), "Install “demo”?");
        // An empty name turns Install off; typing one names it.
        form.name_row.set_text("  ");
        assert!(!form.dialog.is_response_enabled("install"));
        form.name_row.set_text(name);
        assert_eq!(form.dialog.heading().unwrap(), format!("Install “{name}”?"));
        assert!(form.dialog.is_response_enabled("install"));
        if form.own_folder.is_sensitive() {
            form.own_folder.set_active(false);
        }
        form.dialog.emit_by_name::<()>("response", &[&"install"]);
        let want = format!("Installed {name} in your home folder.");
        settle("the install", || ui.apps.note.label().starts_with(&want));
    };
    run("Demo Tool");
    assert_eq!(home_titles(&ui), ["Demo Tool"]);
    let record = gm_system::sandbox::read_record(&places).unwrap();
    assert_eq!(record.apps.len(), 1);
    assert_eq!(record.apps[0].id, "demo-tool");
    let row = rows(&ui.apps.home_list).remove(0);
    assert!(
        row.subtitle().unwrap().starts_with("From demo.example · "),
        "{:?}",
        row.subtitle()
    );
    // Installing it again under another name keeps the one record.
    run("Demo again");
    assert_eq!(home_titles(&ui), ["Demo again"]);
    let record = gm_system::sandbox::read_record(&places).unwrap();
    assert_eq!(record.apps.len(), 1);
    assert_eq!(record.apps[0].id, "demo-tool");
    let home = dir.join("home");
    let rc = std::fs::read_to_string(home.join(".bashrc")).unwrap();
    assert_eq!(
        rc.matches("# Added by Gimbal Manager for demo-tool")
            .count(),
        1
    );

    // Rename: only the name changes.
    let row = rows(&ui.apps.home_list).remove(0);
    find_button(row.upcast_ref(), "rename-home-demo-tool")
        .expect("the Rename button")
        .emit_clicked();
    let (d, entry) = ui.apps.rename_home.borrow().clone().unwrap();
    assert_eq!(entry.text(), "Demo again");
    entry.set_text("");
    assert!(!d.is_response_enabled("rename"));
    entry.set_text("Demo");
    assert!(d.is_response_enabled("rename"));
    d.emit_by_name::<()>("response", &[&"rename"]);
    assert_eq!(ui.apps.note.label(), "Renamed Demo again to Demo.");
    assert_eq!(home_titles(&ui), ["Demo"]);
    let record = gm_system::sandbox::read_record(&places).unwrap();
    assert_eq!(record.apps[0].id, "demo-tool");
    assert_eq!(record.apps[0].name, "Demo");

    // Remove still takes out the files and the shell lines.
    let row = rows(&ui.apps.home_list).remove(0);
    find_button(row.upcast_ref(), "remove-home-demo-tool")
        .expect("the Remove button")
        .emit_clicked();
    let confirm = ui.apps.remove_home.borrow().clone().unwrap();
    confirm.emit_by_name::<()>("response", &[&"remove"]);
    assert_eq!(ui.apps.note.label(), "Removed Demo.");
    assert!(!home.join(".demo/bin/demo").exists());
    assert_eq!(
        std::fs::read_to_string(home.join(".bashrc")).unwrap(),
        "alias ll='ls -l'\n"
    );
}

fn find_button(w: &gtk::Widget, name: &str) -> Option<gtk::Button> {
    if w.widget_name() == name {
        return w.clone().downcast().ok();
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(b) = find_button(&c, name) {
            return Some(b);
        }
        child = c.next_sibling();
    }
    None
}

#[gtk::test]
fn a_run_again_shows_the_script_another_linux() {
    let (ui, _, dir) = window_with_apps("sandbox-again", "no-device\n");
    sandbox_fixture(&dir);
    crate::sandbox_ui::start(
        &ui.apps,
        "curl -fsSL https://demo.example/install.sh | bash",
        gm_core::sandbox::Distro::ThisSystem,
    );
    let first = review(&ui);
    assert_eq!(first.report.distro, gm_core::sandbox::Distro::ThisSystem);
    first.distro.set_selected(1);
    first.dialog.emit_by_name::<()>("response", &[&"again"]);
    assert!(!first.work.dir.exists());
    settle("the second review", || {
        ui.apps
            .review
            .borrow()
            .as_ref()
            .is_some_and(|f| f.report.distro == gm_core::sandbox::Distro::Ubuntu)
    });
    let second = ui.apps.review.borrow().clone().unwrap();
    assert_eq!(second.distro.selected(), 1);
    second.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

// ---- The review's choices in plain words (M44) -----------------------------

#[test]
fn own_flags_and_their_values_are_kept_from_gapplication() {
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        crate::own_flags_removed(args(&[
            "gimbal-manager",
            "--install-command",
            "curl -fsSL https://x/install.sh | bash",
            "--store"
        ])),
        ["gimbal-manager"]
    );
    assert_eq!(
        crate::own_flags_removed(args(&[
            "gimbal-manager",
            "--welcome-app",
            "hermes",
            "/tmp/a.deb"
        ])),
        ["gimbal-manager", "/tmp/a.deb"]
    );
}

/// The demo stand-in with Hermes's own shell lines instead of the demo's:
/// `~/.local/bin`, which Gimbal OS already has, in .bashrc and .profile.
fn hermes_lines_fixture(dir: &std::path::Path) {
    sandbox_fixture(dir);
    let line = "# Hermes Agent command\ncase \":$PATH:\" in *\":$HOME/.local/bin:\"*) ;; *) export PATH=\"$HOME/.local/bin:$PATH\" ;; esac\n";
    let home = dir.join("sandbox-fixture/home");
    std::fs::write(home.join(".bashrc"), line).unwrap();
    std::fs::write(home.join(".profile"), line).unwrap();
}

#[gtk::test]
fn lines_gimbal_os_already_has_are_one_sentence_and_not_added() {
    let (ui, _, dir) = window_with_apps("shell-not-needed", "no-device\n");
    hermes_lines_fixture(&dir);
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = review(&ui);
    assert_eq!(form.report.shell.len(), 2);
    let d: &gtk::Widget = form.dialog.upcast_ref();
    let line: gtk::Label = find_named(d, "shell-not-needed").expect("the one sentence");
    assert_eq!(
        line.label(),
        "demo also wanted to add ~/.local/bin to the folders your terminal looks in for commands, in ~/.bashrc and ~/.profile. Gimbal OS already does that, so nothing is added."
    );
    assert!(
        find_named::<gtk::Expander>(d, "shell-lines").is_some(),
        "the lines stay visible"
    );
    assert!(
        find_named::<adw::ExpanderRow>(d, "shell-file").is_none(),
        "nothing to tick"
    );
    assert!(form.shell.iter().all(|c| !c.is_active()));
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    settle("the install", || {
        ui.apps.note.label().starts_with("Installed")
    });
    let home = dir.join("home");
    assert_eq!(
        std::fs::read_to_string(home.join(".bashrc")).unwrap(),
        "alias ll='ls -l'\n"
    );
    assert!(!home.join(".profile").exists());
}

#[gtk::test]
fn each_file_says_what_it_is_for_what_its_lines_do_and_what_leaving_them_out_means() {
    let (ui, _, dir) = window_with_apps("shell-words", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(
        dir.join("sandbox-fixture/home/.bashrc"),
        "export PATH=\"$HOME/.demo/bin:$PATH\"\nexport DEMO_API_TOKEN=abc123\n",
    )
    .unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = review(&ui);
    let d: &gtk::Widget = form.dialog.upcast_ref();
    let row: adw::ExpanderRow = find_named(d, "shell-file").expect("the .bashrc row");
    assert_eq!(row.title(), "Each terminal window you open (~/.bashrc)");
    let sub = row.subtitle();
    assert!(sub.contains("Read each time a terminal opens."), "{sub}");
    assert!(
        sub.contains("Lets you type demo in a terminal: adds ~/.demo/bin to the folders a terminal looks in for commands."),
        "{sub}"
    );
    assert!(
        sub.contains("Without it, type demo by its full path (~/.demo/bin/demo)."),
        "{sub}"
    );
    assert!(
        sub.contains("Sets DEMO_API_TOKEN (a value the installer chose)"),
        "{sub}"
    );
    assert!(!sub.contains("abc123"));
    assert!(form.shell[0].is_active(), "needed, and your shell reads it");
    assert!(shown_text(d).contains("Lines it adds to your terminal's settings"));
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn needed_lines_are_ticked_even_without_the_file_but_not_a_new_bash_profile() {
    let (ui, _, dir) = window_with_apps("shell-no-file", "no-device\n");
    sandbox_fixture(&dir);
    // Like Kyle's home: no shell files at all.
    std::fs::remove_file(dir.join("home/.bashrc")).unwrap();
    let home = dir.join("sandbox-fixture/home");
    std::fs::write(home.join(".profile"), ". \"$HOME/.cargo/env\"\n").unwrap();
    std::fs::write(home.join(".bash_profile"), ". \"$HOME/.cargo/env\"\n").unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = review(&ui);
    let ticked: Vec<(String, bool)> = form
        .report
        .shell
        .iter()
        .zip(&form.shell)
        .map(|(e, c)| (e.file.clone(), c.is_active()))
        .collect();
    let get = |f: &str| ticked.iter().find(|(n, _)| n == f).map(|(_, t)| *t);
    if std::env::var("SHELL").is_ok_and(|s| s.ends_with("/bash")) {
        assert_eq!(get(".bashrc"), Some(true), "{ticked:?}");
        assert_eq!(get(".profile"), Some(true), "{ticked:?}");
    }
    assert_eq!(get(".bash_profile"), Some(false), "{ticked:?}");
    assert!(
        shown_text(form.dialog.upcast_ref())
            .contains("making one would stop bash reading ~/.profile")
    );
    // They're only added when it's copied into the home folder (M51).
    form.own_folder.set_active(false);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    settle("the install", || {
        ui.apps.note.label().starts_with("Installed")
    });
    let real = dir.join("home");
    if std::env::var("SHELL").is_ok_and(|s| s.ends_with("/bash")) {
        assert!(
            std::fs::read_to_string(real.join(".bashrc"))
                .unwrap()
                .contains("# Added by Gimbal Manager for demo")
        );
    }
    assert!(!real.join(".bash_profile").exists());
}

#[gtk::test]
fn tell_the_script_says_what_each_choice_does_and_when_it_applies() {
    let (ui, _, dir) = window_with_apps("tell-the-script", "no-device\n");
    sandbox_fixture(&dir);
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = review(&ui);
    let row = &form.distro;
    assert_eq!(row.title(), "Tell the script this is");
    assert!(
        row.subtitle()
            .unwrap()
            .starts_with("The installer sees this computer as it is.")
    );
    assert_eq!(form.dialog.response_label("again"), "Run again");
    row.set_selected(1);
    assert!(
        row.subtitle()
            .unwrap()
            .starts_with("The installer is told this is Ubuntu")
    );
    assert_eq!(form.dialog.response_label("again"), "Run again as Ubuntu");
    row.set_selected(0);
    assert_eq!(form.dialog.response_label("again"), "Run again");
    // It never says NixOS (D5).
    assert!(!shown_text(form.dialog.upcast_ref()).contains("NixOS"));
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

/// A stand-in run that installs nothing, with `trace`, `events` and
/// `output` of its own.
fn nothing_fixture(dir: &std::path::Path, trace: &str, events: &str, output: &str) {
    let fx = dir.join("sandbox-fixture");
    std::fs::create_dir_all(fx.join("home")).unwrap();
    std::fs::write(fx.join("trace"), trace).unwrap();
    std::fs::write(fx.join("events"), events).unwrap();
    std::fs::write(fx.join("output"), output).unwrap();
    std::fs::create_dir_all(dir.join("home")).unwrap();
}

#[gtk::test]
fn the_hint_says_why_and_runs_again_as_ubuntu() {
    let (ui, _, dir) = window_with_apps("why-ubuntu", "no-device\n");
    nothing_fixture(
        &dir,
        "+ . /etc/os-release\n+ command -v apt-get\n",
        "missing\x1fapt-get\n",
        "Unsupported Linux.\n",
    );
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = review(&ui);
    let d: &gtk::Widget = form.dialog.upcast_ref();
    let why: gtk::Label = find_named(d, "other-linux-reason").expect("the reason");
    assert!(
        why.label().starts_with(
            "It checked which Linux this is and tried apt-get, which Gimbal OS doesn't have."
        ),
        "{}",
        why.label()
    );
    assert!(
        find_named::<gtk::Expander>(d, "other-linux").is_none(),
        "the row is in view"
    );
    find_button(d, "run-as-ubuntu")
        .expect("the button")
        .emit_clicked();
    settle("the run as Ubuntu", || {
        ui.apps
            .review
            .borrow()
            .as_ref()
            .is_some_and(|f| f.report.distro == gm_core::sandbox::Distro::Ubuntu)
    });
    let second = ui.apps.review.borrow().clone().unwrap();
    assert!(find_named::<gtk::Label>(second.dialog.upcast_ref(), "store-chose-ubuntu").is_none());
    second.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn with_no_sign_the_row_waits_under_details() {
    let (ui, _, dir) = window_with_apps("no-sign", "no-device\n");
    nothing_fixture(&dir, "+ uname -m\n", "", "Done.\n");
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = review(&ui);
    let d: &gtk::Widget = form.dialog.upcast_ref();
    let other: gtk::Expander = find_named(d, "other-linux").expect("Run it showing another Linux");
    assert_eq!(other.label().unwrap(), "Run it showing another Linux");
    // Closed, the expander keeps its content out of the window.
    let inside = other.child().expect("the row's list");
    assert!(form.distro.is_ancestor(&inside));
    assert!(find_named::<gtk::Label>(d, "other-linux-reason").is_none());
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn the_store_says_it_chose_ubuntu() {
    let (ui, _, dir) = window_with_apps("store-ubuntu", "no-device\n");
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1,"apps":{},"commands":{"demo.example/install.sh":{"attr":"demo","name":"Demo","version":"1.0","distro":"ubuntu"}}}"#,
    )
    .unwrap();
    sandbox_fixture(&dir);
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::Ubuntu);
    let form = review(&ui);
    let l: gtk::Label =
        find_named(form.dialog.upcast_ref(), "store-chose-ubuntu").expect("who chose it");
    assert_eq!(
        l.label(),
        "Gimbal shows this installer Ubuntu: it only supports Debian-based Linux."
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn an_installer_that_refuses_nixos_is_quoted_with_the_nixos_version_offered() {
    let (ui, _, dir) = window_with_apps("says-nixos", "no-device\n");
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1,"apps":{},"commands":{"demo.example/install.sh":{"attr":"demo","name":"Demo","version":"1.0"}}}"#,
    )
    .unwrap();
    nothing_fixture(
        &dir,
        "+ . /etc/os-release\n",
        "",
        "Detected nixos.\nNixOS is not supported: install demo from nixpkgs instead.\n",
    );
    std::fs::write(dir.join("sandbox-fixture/ending"), "failed 1").unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let d = unfinished(&ui);
    let w: &gtk::Widget = d.upcast_ref();
    let said: gtk::Label = find_named(w, "installer-nixos-line").expect("the installer's line");
    assert_eq!(
        said.label(),
        "The installer said: “NixOS is not supported: install demo from nixpkgs instead.”"
    );
    let b = find_button(w, "install-nixos-version").expect("the NixOS version");
    assert_eq!(b.label().unwrap(), "Install the NixOS version instead");
    // The didn't-finish dialog's button follows the choice too.
    let row: adw::ComboRow = find_named(w, "tell-the-script").unwrap();
    row.set_selected(1);
    assert_eq!(d.response_label("again"), "Try again as Ubuntu");
    b.emit_clicked();
    assert!(ui.apps.unfinished.borrow().is_none());
}

#[gtk::test]
fn menu_entries_gimbal_didnt_install_are_listed_without_remove() {
    let (ui, _, dir) = window_with_apps("found", "no-device\n");
    let apps = dir.join("home/.local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        apps.join("zed.desktop"),
        "[Desktop Entry]\nName=Zed\nExec=zed\n",
    )
    .unwrap();
    crate::apps_page::refresh(&ui.apps);
    assert!(ui.apps.found_group.is_visible());
    let found = rows(&ui.apps.found_list);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title(), "Zed");
    assert!(find_button(found[0].upcast_ref(), "remove-home-zed").is_none());
}

const RECIPE_INDEX: &str = r#"{"version":1,"apps":{},"commands":{},"recipes":{
  "docker":{"name":"Docker","summary":"Runs containers.",
    "changes":["Turn on the Docker service","Add you to the docker group"],
    "links":["get.docker.com"],
    "packages":["docker-ce","docker-ce-cli","containerd.io"],
    "covers":["usermod docker","systemctl docker","download.docker.com","docker.list","docker.asc"],
    "distro":"ubuntu"}},
  "debPackages":{
    "git":{"kind":"program","provides":["git-2.51.0"]},
    "jq":{"kind":"program","provides":["jq-1.8.1"]},
    "libfuse3-4":{"kind":"library","provides":["fuse-3.18.2"]}}}"#;

#[gtk::test]
fn a_link_a_recipe_stands_for_is_set_up_the_gimbal_way() {
    let (ui, _, dir) = window_with_apps("recipe-link", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), RECIPE_INDEX).unwrap();
    command_dialog(&ui, "curl -fsSL https://get.docker.com | sh");
    assert!(ui.apps.unknown.borrow().is_none(), "no sandbox offer");
    let offer = ui
        .apps
        .recipe_choice
        .borrow()
        .clone()
        .expect("the recipe offer");
    assert_eq!(offer.heading().unwrap(), "Set up “Docker” the Gimbal way?");
    offer.emit_by_name::<()>("response", &[&"setup"]);
    assert!(finish(&ui).ok);
    assert_eq!(app_titles(&ui), ["Docker"]);
    let apps = gm_system::installed(&dir).unwrap();
    let r = apps.recipe("docker").unwrap();
    assert_eq!(r.instead_of, "get.docker.com");
    assert_eq!(r.users.len(), 1);

    crate::apps_page::run(&ui.apps, crate::apps_page::Job::Remove("docker".into()));
    assert!(finish(&ui).ok);
    assert!(gm_system::installed(&dir).unwrap().recipes.is_empty());
}

/// Docker's real recorded lines, plus the fixture's home-folder files.
const DOCKER_EVENTS: &str = "root\x1fsudo\x1f-E\x1fsh\x1f-c\x1fapt-get -qq update >/dev/null\nroot\x1fsudo\x1f-E\x1fsh\x1f-c\x1fDEBIAN_FRONTEND=noninteractive apt-get -y -qq install ca-certificates curl >/dev/null\nroot\x1fsudo\x1f-E\x1fsh\x1f-c\x1fcurl -fsSL \"https://download.docker.com/linux/ubuntu/gpg\" -o /etc/apt/keyrings/docker.asc\nroot\x1fsudo\x1f-E\x1fsh\x1f-c\x1fDEBIAN_FRONTEND=noninteractive apt-get -y -qq install docker-ce docker-ce-cli containerd.io >/dev/null\nroot\x1fsudo\x1f-E\x1fsh\x1f-c\x1fsystemctl enable --now docker.service 2>/dev/null\nroot\x1fsudo\x1fcp\x1fdemo\x1f/usr/local/bin/demo\n";

#[gtk::test]
fn a_sandbox_run_sets_up_its_recipe_first_then_copies_its_files() {
    let (ui, _, dir) = window_with_apps("recipe-sandbox", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), RECIPE_INDEX).unwrap();
    sandbox_fixture_with(&dir, DOCKER_EVENTS);
    crate::sandbox_ui::start(
        &ui.apps,
        "curl -fsSL https://demo.example/install.sh | bash",
        gm_core::sandbox::Distro::Ubuntu,
    );
    let form = review(&ui);
    assert_eq!(form.dialog.heading().unwrap(), "Install “demo”?");
    let t = &form.translation;
    assert_eq!(t.recipes(), ["docker"]);
    assert_eq!(t.covered_by("docker").len(), 3);
    assert_eq!(t.not_needed().len(), 2);
    assert_eq!(t.unknown(), ["sudo cp demo /usr/local/bin/demo"]);
    assert_eq!(form.recipes.len(), 1);
    assert!(form.recipes[0].2.is_active());

    // As before M51: copied into the home folder.
    form.own_folder.set_active(false);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    // The recipe's job first...
    assert!(finish(&ui).ok);
    assert!(
        gm_system::installed(&dir)
            .unwrap()
            .recipe("docker")
            .is_some()
    );
    // ...then the files.
    settle("the copy", || {
        ui.apps.note.label().starts_with("Installed demo")
    });
    assert!(dir.join("home/.demo/bin/demo").is_file());
    assert!(!form.work.dir.exists());
    assert!(
        ui.apps.last_toast.borrow().starts_with("Installed demo"),
        "one toast, at the end of the chain"
    );
}

#[gtk::test]
fn a_run_with_only_a_recipe_offers_to_set_it_up() {
    let (ui, _, dir) = window_with_apps("recipe-only", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), RECIPE_INDEX).unwrap();
    sandbox_fixture_with(&dir, DOCKER_EVENTS);
    // Nothing in the home folder this time.
    std::fs::remove_dir_all(dir.join("sandbox-fixture/home")).unwrap();
    std::fs::create_dir_all(dir.join("sandbox-fixture/home")).unwrap();
    crate::sandbox_ui::start(
        &ui.apps,
        "curl -fsSL https://demo.example/install.sh | bash",
        gm_core::sandbox::Distro::Ubuntu,
    );
    let form = review(&ui);
    assert_eq!(form.dialog.heading().unwrap(), "Set up Docker?");
    assert_eq!(form.dialog.response_label("install"), "Set up");
    // Unticking the recipe leaves nothing to do.
    form.recipes[0].2.set_active(false);
    assert!(!form.dialog.is_response_enabled("install"));
    form.recipes[0].2.set_active(true);
    assert!(form.dialog.is_response_enabled("install"));
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    assert!(
        gm_system::installed(&dir)
            .unwrap()
            .recipe("docker")
            .is_some()
    );
    for _ in 0..20 {
        glib::MainContext::default().iteration(false);
    }
    assert!(!form.work.dir.exists());
    assert_eq!(*ui.apps.last_toast.borrow(), "Docker is set up.");
}

#[gtk::test]
fn apt_packages_install_after_the_recipe_and_before_the_files() {
    let (ui, _, dir) = window_with_apps("translated", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), RECIPE_INDEX).unwrap();
    sandbox_fixture_with(
        &dir,
        "root\x1fsudo\x1fapt-get\x1finstall\x1f-y\x1fdocker-ce\x1fgit\nroot\x1fsudo\x1fapt-get\x1finstall\x1f-y\x1fjq\x1flibfuse3-4\x1fcurl\n",
    );
    crate::sandbox_ui::start(
        &ui.apps,
        "curl -fsSL https://demo.example/install.sh | bash",
        gm_core::sandbox::Distro::Ubuntu,
    );
    let form = review(&ui);
    assert_eq!(form.translation.recipes(), ["docker"]);
    assert_eq!(form.translation.debs(), ["git", "jq", "libfuse3-4"]);
    assert!(form.translation.unknown().is_empty());
    let packages = form.packages.clone().expect("the packages row");
    assert!(packages.is_active());
    // With the files, the recipe and the packages all unticked or absent,
    // there's still the files: Install stays on.
    form.recipes[0].2.set_active(false);
    packages.set_active(false);
    assert!(form.dialog.is_response_enabled("install"));
    form.recipes[0].2.set_active(true);
    packages.set_active(true);

    // As before M51: copied into the home folder.
    form.own_folder.set_active(false);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok, "the recipe");
    // The next job's dialog replaces the first.
    settle("the packages job", || {
        gm_system::installed(&dir)
            .unwrap()
            .translated("command-demo")
            .is_some()
    });
    let apps = gm_system::installed(&dir).unwrap();
    assert!(apps.recipe("docker").is_some());
    assert_eq!(
        apps.translated("command-demo").unwrap().debs,
        ["git", "jq", "libfuse3-4"]
    );
    settle("the copy", || {
        ui.apps.note.label().starts_with("Installed demo")
    });
    assert!(dir.join("home/.demo/bin/demo").is_file());
    assert!(app_titles(&ui).contains(&"Packages for demo".to_string()));

    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Remove("command-demo".into()),
    );
    assert!(finish(&ui).ok);
    assert!(gm_system::installed(&dir).unwrap().translated.is_empty());
}

#[gtk::test]
fn the_agents_page_saves_settings_and_keeps_the_key_out_of_files() {
    let (ui, _, dir) = window_with_apps("assistant-page", "no-device\n");
    let page = ui.agents.clone();
    assert!(!page.enabled.is_active(), "off until turned on");
    // Off: only the switch and its line, the rest hidden (AG1).
    assert!(page.off_line.is_visible());
    assert!(!page.assistant_group.is_visible() && !page.functions_group.is_visible());
    assert!(!page.web_group.is_visible());
    assert!(
        !dir.join("agents.json").exists(),
        "nothing saved until changed"
    );
    page.enabled.set_active(true);
    assert!(!page.off_line.is_visible());
    assert!(page.assistant_group.is_visible() && page.functions_group.is_visible());
    assert_eq!(page.model.text(), "claude-opus-5-5");
    assert!(page.privacy.label().contains("sent to api.anthropic.com"));
    let saved = saved_agents(&dir);
    assert!(saved.enabled);

    // The key goes to the keyring and the field is emptied.
    page.key.set_text("sk-test-123");
    page.key.emit_by_name::<()>("apply", &[]);
    assert_eq!(page.key.text(), "");
    settle("the key", || dir.join("keys/anthropic").exists());
    settle("the key state", || page.forget.is_visible());
    assert_eq!(
        std::fs::read_to_string(dir.join("keys/anthropic")).unwrap(),
        "sk-test-123"
    );
    let settings_text = std::fs::read_to_string(dir.join("agents.json")).unwrap();
    assert!(
        !settings_text.contains("sk-test"),
        "never in the settings file"
    );
    page.forget.emit_clicked();
    settle("forgotten", || !dir.join("keys/anthropic").exists());

    // A local server: its own model and address, and it stays here.
    page.provider.set_selected(
        gm_core::assistant::Provider::ALL
            .iter()
            .position(|p| *p == gm_core::assistant::Provider::Compatible)
            .unwrap() as u32,
    );
    assert_eq!(page.model.text(), "");
    assert_eq!(
        page.settings().assistant.thinking,
        gm_core::assistant::Thinking::Off,
        "a local server starts with no thinking"
    );
    assert!(page.endpoint.is_visible());
    page.model.set_text("qwen3");
    page.endpoint.set_text("http://127.0.0.1:11434/v1");
    assert!(page.privacy.label().contains("stays on this computer"));
    let saved = saved_agents(&dir).assistant;
    assert_eq!(saved.provider, gm_core::assistant::Provider::Compatible);
    assert_eq!(saved.model, "qwen3");
}

#[gtk::test]
fn agent_programs_on_the_assistant_page_have_no_key_or_address() {
    use gm_core::assistant::Provider;
    let (ui, _, dir) = window_with_apps("assistant-agents", "no-device\n");
    let page = ui.agents.clone();
    page.enabled.set_active(true);
    let at = |p: Provider| Provider::ALL.iter().position(|x| *x == p).unwrap() as u32;

    page.provider.set_selected(at(Provider::ClaudeCode));
    assert_eq!(page.model.text(), "", "blank: Claude Code's own model");
    assert!(!page.endpoint.is_visible());
    assert!(!page.key.is_visible() && !page.key_state.is_visible());
    assert!(page.thinking.is_visible());
    assert!(page.privacy.label().contains("through Claude Code"));
    let saved = saved_agents(&dir).assistant;
    assert_eq!(saved.provider, Provider::ClaudeCode);

    page.provider.set_selected(at(Provider::Opencode));
    assert!(!page.thinking.is_visible(), "OpenCode sets thinking itself");
    assert!(!page.key.is_visible() && !page.endpoint.is_visible());
    page.model.set_text("qwen36");
    assert!(page.privacy.label().contains("provider/model"));
    page.model.set_text("strata/qwen36");
    assert!(page.privacy.label().contains("through OpenCode"));
    let saved = saved_agents(&dir).assistant;
    assert_eq!(saved.provider, Provider::Opencode);
    assert_eq!(saved.model, "strata/qwen36");
}

/// The saved agent settings (`agents.json`, D16).
fn saved_agents(dir: &std::path::Path) -> gm_core::agents::AgentSettings {
    gm_system::assistant::load_agents(&dir.join("agents.json"), &dir.join("assistant.json"))
}

fn assistant_fixture(dir: &std::path::Path, enabled: bool) {
    std::fs::write(dir.join("nixpkgs-apps.json"), RECIPE_INDEX).unwrap();
    std::fs::write(
        dir.join("assistant.json"),
        format!(r#"{{"enabled":{enabled},"provider":"compatible","model":"qwen3","endpoint":"http://127.0.0.1:11434/v1"}}"#),
    )
    .unwrap();
    let fake = dir.join("assistant-fake");
    std::fs::create_dir_all(&fake).unwrap();
    std::fs::write(
        fake.join("search.json"),
        r#"{"nginx":[{"attr":"nginx","version":"1.29.1","description":"A web server"}],
            "libfoo1":[],"foo":[{"attr":"libfoo","version":"1.0","description":"Foo library"}]}"#,
    )
    .unwrap();
    std::fs::write(
        fake.join("known.json"),
        r#"{"nginx":{"name":"nginx-1.29.1","free":true,"broken":false},
            "libfoo":{"name":"libfoo-1.0","free":true,"broken":false},
            "unfreeapp":{"name":"unfreeapp-1","free":false,"broken":false}}"#,
    )
    .unwrap();
    std::fs::write(
        fake.join("answer.json"),
        r#"{"entries":[
          {"line":"sudo apt-get install -y nginx libfoo1","action":"package","value":"nginx","why":"nixpkgs has nginx."},
          {"line":"sudo apt-get install -y nginx libfoo1","action":"library","value":"libfoo","why":"libfoo provides libfoo.so.1."},
          {"line":"sudo apt-get install -y unfreeapp","action":"package","value":"unfreeapp","why":"It's in nixpkgs."},
          {"line":"sudo usermod -aG docker kyle","action":"recipe","value":"docker","why":"The Docker recipe adds the group."},
          {"line":"sudo thing","action":"recipe","value":"made-up","why":"?"},
          {"line":"sudo mv demo /usr/local/bin/demo","action":"unsupported","value":"","why":"Writes outside the home folder."}
        ]}"#,
    )
    .unwrap();
    sandbox_fixture_with(
        dir,
        "root\x1fsudo\x1fapt-get\x1finstall\x1f-y\x1fnginx\x1flibfoo1\nroot\x1fsudo\x1fmv\x1fdemo\x1f/usr/local/bin/demo\nmissing\x1ffoo\n",
    );
}

#[gtk::test]
fn the_assistants_checked_suggestions_install_with_the_rest() {
    let (ui, _, dir) = window_with_apps("assistant-review", "no-device\n");
    assistant_fixture(&dir, true);
    crate::sandbox_ui::start(
        &ui.apps,
        "curl -fsSL https://demo.example/install.sh | bash",
        gm_core::sandbox::Distro::Ubuntu,
    );
    let form = review(&ui);
    assert_eq!(form.translation.unknown().len(), 2);
    let ask = form.ask.clone().expect("the assistant is on");
    ask.emit_clicked();
    settle("the suggestions", || !form.suggestions.borrow().is_empty());
    let request = std::fs::read_to_string(dir.join("assistant-fake/last-request.txt")).unwrap();
    assert!(request.contains("sudo apt-get install -y nginx libfoo1"));
    assert!(
        request.contains("A web server"),
        "the lookup's candidates go along"
    );
    assert!(request.contains("Foo library"), "and the missing command's");
    {
        let picks = form.suggestions.borrow();
        let state: Vec<(&str, bool)> = picks
            .iter()
            .map(|p| (p.suggestion.value.as_str(), p.check.is_some()))
            .collect();
        assert_eq!(
            state,
            [
                ("nginx", true),
                ("libfoo", true),
                ("unfreeapp", false),
                ("docker", true),
                ("made-up", false),
                ("", false)
            ]
        );
        assert!(picks[2].note.contains("isn't free software"));
        assert!(picks[4].note.contains("no such recipe"));
    }
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok, "the recipe");
    settle("the packages", || {
        gm_system::installed(&dir)
            .unwrap()
            .translated("command-demo")
            .is_some()
    });
    let apps = gm_system::installed(&dir).unwrap();
    assert!(apps.recipe("docker").is_some());
    let t = apps.translated("command-demo").unwrap();
    assert_eq!(t.packages, ["nginx"]);
    assert_eq!(t.libraries, ["libfoo"]);
    assert!(t.debs.is_empty());
}

#[gtk::test]
fn with_ai_off_the_review_says_nothing_about_it() {
    let (ui, _, dir) = window_with_apps("assistant-off", "no-device\n");
    assistant_fixture(&dir, false);
    crate::sandbox_ui::start(
        &ui.apps,
        "curl -fsSL https://demo.example/install.sh | bash",
        gm_core::sandbox::Distro::Ubuntu,
    );
    let form = review(&ui);
    assert!(form.ask.is_none());
    // D16: no button, no "turn it on" line, no mention at all.
    assert_vanilla(&ui, "the review");
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

// ---- Installer questions (P6d A) -----------------------------------------

fn run_form(ui: &Ui) -> Rc<crate::sandbox_ui::RunForm> {
    settle("the run", || ui.apps.run.borrow().is_some());
    ui.apps.run.borrow().clone().unwrap()
}

/// Every label's text under a widget (labels, rows' titles and subtitles).
fn shown_text(w: &gtk::Widget) -> String {
    let mut all = Vec::new();
    all_widgets(w, &mut all);
    let mut out = String::new();
    for w in all {
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            out.push_str(&l.label());
            out.push('\n');
        }
    }
    out
}

#[gtk::test]
fn a_yes_no_question_is_answered_in_the_run_dialog() {
    let (ui, _, dir) = window_with_apps("question-yn", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(
        dir.join("sandbox-fixture/question"),
        "Install demo to ~/.demo? [y/N] ",
    )
    .unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = run_form(&ui);
    settle("the question", || form.question.is_visible());
    assert!(
        form.question_label
            .label()
            .contains("Install demo to ~/.demo? [y/N]")
    );
    assert!(form.yes.is_visible() && form.no.is_visible());
    assert!(!WidgetExt::is_visible(&form.entry) && !form.send.is_visible());
    assert_eq!(form.default.label().unwrap(), "Use the default (No)");
    form.yes.emit_clicked();
    assert!(!form.question.is_visible());
    let review = review(&ui);
    assert_eq!(review.report.answers.len(), 1);
    assert_eq!(review.report.answers[0].answer, "y");
    let text = shown_text(review.dialog.upcast_ref());
    assert!(text.contains("Your answers to the installer"), "{text}");
    assert!(text.contains("You answered: y"), "{text}");
    assert_vanilla(&ui, "the review with an answer");
    review.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn a_secret_answer_is_hidden_and_never_shown_again() {
    let (ui, _, dir) = window_with_apps("question-secret", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(
        dir.join("sandbox-fixture/question"),
        "Enter your API token: ",
    )
    .unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = run_form(&ui);
    settle("the question", || form.question.is_visible());
    assert!(form.password.is_visible() && !WidgetExt::is_visible(&form.entry));
    assert!(!form.yes.is_visible());
    form.password.set_text("s3cret-token");
    form.send.emit_clicked();
    assert_eq!(form.password.text(), "", "the field is emptied");
    let review = review(&ui);
    let a = &review.report.answers[0];
    assert!(a.secret && a.answer.is_empty());
    let text = shown_text(review.dialog.upcast_ref());
    assert!(text.contains("an answer was typed (not shown)"), "{text}");
    assert!(!text.contains("s3cret-token"), "{text}");
    review.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn a_typed_answer_and_the_default() {
    let (ui, _, dir) = window_with_apps("question-text", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(dir.join("sandbox-fixture/question"), "Where should it go? ").unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = run_form(&ui);
    settle("the question", || form.question.is_visible());
    assert!(WidgetExt::is_visible(&form.entry) && form.send.is_visible());
    assert_eq!(form.default.label().unwrap(), "Use the default");
    form.default.emit_clicked();
    let review = review(&ui);
    assert_eq!(review.report.answers[0].shown(), "the default");
    review.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

// ---- A run that didn't finish (M36) ---------------------------------------

/// The open "didn't finish" dialog, once the run has ended.
fn unfinished(ui: &Ui) -> adw::AlertDialog {
    settle("the unfinished run's dialog", || {
        ui.apps.unfinished.borrow().is_some()
    });
    ui.apps.unfinished.borrow().clone().unwrap()
}

/// How many check boxes are under a widget.
fn check_buttons(w: &gtk::Widget) -> usize {
    let mut all = Vec::new();
    all_widgets(w, &mut all);
    all.iter().filter(|w| w.is::<gtk::CheckButton>()).count()
}

#[gtk::test]
fn stop_asks_first_and_a_stopped_run_offers_only_dont_install_and_try_again() {
    let (ui, _, dir) = window_with_apps("stopped-run", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(dir.join("sandbox-fixture/question"), "Where should it go? ").unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let form = run_form(&ui);
    settle("the question", || form.question.is_visible());

    // Stop asks; Keep going brings the run back, still running.
    form.dialog.emit_by_name::<()>("response", &[&"stop"]);
    let confirm = form.confirm.borrow().clone().expect("Stop the installer?");
    assert_eq!(confirm.heading().unwrap(), "Stop the installer?");
    assert!(confirm.body().contains("Nothing has been installed yet"));
    assert_eq!(confirm.default_response().unwrap(), "keep");
    confirm.emit_by_name::<()>("response", &[&"keep"]);
    spin();
    assert!(!form.control.was_stopped());
    assert!(ui.apps.run.borrow().is_some());
    assert_eq!(
        ui.window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>(),
        Some(form.dialog.clone()),
        "the run's dialog is back"
    );

    // Stop, then Stop: the run ends and can't be installed.
    form.dialog.emit_by_name::<()>("response", &[&"stop"]);
    let confirm = form.confirm.borrow().clone().unwrap();
    confirm.emit_by_name::<()>("response", &[&"stop"]);
    let d = unfinished(&ui);
    assert!(ui.apps.review.borrow().is_none(), "no install review");
    assert!(
        d.heading().unwrap().starts_with("You stopped "),
        "{:?}",
        d.heading()
    );
    assert!(
        d.body()
            .starts_with("Nothing on your computer has changed.")
    );
    assert!(d.body().contains("got as far as putting"), "{}", d.body());
    assert_eq!(d.default_response().unwrap(), "cancel");
    assert_eq!(d.response_label("cancel"), "Don't install");
    assert_eq!(d.response_label("again"), "Try again");
    assert!(!d.has_response("install"));
    assert_eq!(check_buttons(d.upcast_ref()), 0, "nothing to tick");
    assert_eq!(
        ui.apps.last_sandbox_ending.get(),
        Some(gm_core::sandbox::Ending::Stopped)
    );

    // Try again starts it fresh; Don't install throws it away.
    d.emit_by_name::<()>("response", &[&"again"]);
    let again = run_form(&ui);
    settle("the question again", || again.question.is_visible());
    again.default.emit_clicked();
    let review = review(&ui);
    // The run's end closes its dialog with "stop" too: that mustn't ask
    // "Stop the installer?" over the review (seen live, M36).
    assert!(
        again.confirm.borrow().is_none(),
        "no Stop question after the end"
    );
    assert_eq!(
        ui.window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>(),
        Some(review.dialog.clone())
    );
    assert!(!ui.apps.busy.get(), "the welcome can go on");
    assert_eq!(review.dialog.response_label("cancel"), "Don't install");
    review.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(!review.work.dir.exists());
}

#[gtk::test]
fn a_failed_or_timed_out_run_says_nothing_changed() {
    let (ui, _, dir) = window_with_apps("failed-run", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(dir.join("sandbox-fixture/ending"), "failed 2").unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let d = unfinished(&ui);
    assert!(d.heading().unwrap().ends_with("'s installer didn't finish"));
    assert!(
        d.body()
            .starts_with("Nothing on your computer has changed.")
    );
    assert!(d.body().contains("error (code 2)"), "{}", d.body());
    assert!(!d.has_response("install"));
    d.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(ui.apps.unfinished.borrow().is_none());

    std::fs::write(dir.join("sandbox-fixture/ending"), "timed-out").unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let d = unfinished(&ui);
    assert!(d.body().contains("ran for 15 minutes"), "{}", d.body());
    d.emit_by_name::<()>("response", &[&"cancel"]);
}

// ---- A failed run you can read, and the assistant on it (M42) ------------

/// The widget named `name` under `w`.
fn find_named<T: IsA<gtk::Widget>>(w: &gtk::Widget, name: &str) -> Option<T> {
    let mut all = Vec::new();
    all_widgets(w, &mut all);
    all.into_iter()
        .find(|c| c.widget_name() == name)
        .and_then(|c| c.downcast().ok())
}

/// A stand-in installer that fails like Hermes's did (M42): its own log
/// in the sandbox's home names the error; what it printed doesn't.
fn failing_fixture(dir: &std::path::Path) {
    sandbox_fixture(dir);
    let fx = dir.join("sandbox-fixture");
    let logs = fx.join("home/.demo/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(
        logs.join("install.log"),
        format!(
            "==> Building (in {}/.demo)\n\
             .../node-pty install: gyp info using node@26.12.1\n\
             .../node-pty install: gyp ERR! build error\n\
             .../node-pty install: gyp ERR! stack Error: not found: make\n\
             ERR_PNPM_EXECUTOR_LIFECYCLE_SCRIPT_FAILED node-pty@1.1.0 install\n\
             Help: https://demo.example/help\n",
            dir.join("home").display()
        ),
    )
    .unwrap();
    std::fs::write(fx.join("ending"), "failed 1").unwrap();
    std::fs::write(
        fx.join("output"),
        "→ Preparing pinned cua-driver (Computer Use)...\n✗ app products or command publication failed\n",
    )
    .unwrap();
}

#[gtk::test]
fn a_failed_run_keeps_its_installers_log_and_names_the_failed_line() {
    let (ui, _, dir) = window_with_apps("failed-line", "no-device\n");
    failing_fixture(&dir);
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let d = unfinished(&ui);
    let line: gtk::Label = find_named(d.upcast_ref(), "failed-line").expect("the failed line");
    assert_eq!(
        line.label(),
        ".../node-pty install: gyp ERR! stack Error: not found: make"
    );
    assert!(shown_text(d.upcast_ref()).contains("The step that failed said:"));
    // B1, B3: the installer's own log, saved beside Gimbal's, the home as ~.
    let failed = ui.apps.last_failed.borrow().clone().unwrap();
    assert_eq!(failed.kept.len(), 1);
    let kept = &failed.kept[0];
    assert!(kept.ends_with("demo-logs-install.log"), "{kept:?}");
    assert!(kept.starts_with(dir.join("sandbox-logs")));
    let text = std::fs::read_to_string(kept).unwrap();
    assert!(text.starts_with("From ~/.demo/logs/install.log"), "{text}");
    assert!(text.contains("(in ~/.demo)"), "{text}");
    assert!(!text.contains(&dir.join("home").display().to_string()));
    assert!(
        d.body().contains(&format!(
            "The installer's own log is saved in {}.",
            kept.display()
        )),
        "{}",
        d.body()
    );
    assert!(d.body().contains("Its output is saved in"), "{}", d.body());
    // D16: AI is off, so nothing about the assistant.
    assert!(find_button(d.upcast_ref(), "agent-ask-failed-run").is_none());
    assert_vanilla(&ui, "the failed run's dialog");
    d.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(ui.apps.failure_form.borrow().is_none());

    // A run that finishes keeps nothing extra.
    std::fs::remove_file(dir.join("sandbox-fixture/ending")).unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let review = review(&ui);
    assert!(ui.apps.last_failed.borrow().is_none());
    review.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[test]
fn the_saved_files_are_listed() {
    use crate::sandbox_ui::saved_words;
    use std::path::PathBuf;
    let log = PathBuf::from("/s/hermes-1.log");
    assert_eq!(
        saved_words(&log, &[]),
        " Its output is saved in /s/hermes-1.log."
    );
    assert_eq!(
        saved_words(
            &log,
            &[
                PathBuf::from("/s/hermes-1/a.log"),
                PathBuf::from("/s/hermes-1/b.log")
            ]
        ),
        " Its output is saved in /s/hermes-1.log. The installer's own logs are saved in /s/hermes-1/a.log, /s/hermes-1/b.log."
    );
}

/// The assistant allowed, on the local stand-in (C6).
fn failure_assistant(dir: &std::path::Path, answer: &str) {
    std::fs::write(
        dir.join("agents.json"),
        r#"{"enabled":true,"provider":"compatible","model":"qwen3","endpoint":"http://127.0.0.1:11434/v1"}"#,
    )
    .unwrap();
    let fake = dir.join("assistant-fake");
    std::fs::create_dir_all(&fake).unwrap();
    std::fs::write(fake.join("failure.json"), answer).unwrap();
    std::fs::write(
        fake.join("known.json"),
        r#"{"cmake":{"name":"cmake-4.1","free":true,"broken":false},
            "unfreeapp":{"name":"unfreeapp-1","free":false,"broken":false}}"#,
    )
    .unwrap();
    std::fs::write(
        fake.join("bins.json"),
        r#"{"cmake":"/nix/store/fake-cmake-4.1/bin"}"#,
    )
    .unwrap();
}

fn failure_form(ui: &Ui) -> Rc<crate::sandbox_ui::FailureForm> {
    settle("the failed run's assistant part", || {
        ui.apps.failure_form.borrow().is_some()
    });
    ui.apps.failure_form.borrow().clone().unwrap()
}

#[gtk::test]
fn the_assistant_on_a_failed_run_offers_another_way() {
    let (ui, _, dir) = window_with_apps_then("failed-ask-way", "no-device\n", |dir| {
        failure_assistant(
            dir,
            r#"{"cause":"The desktop app needs a C compiler to build a part of it. The sandbox had none.",
                "action":"try_variant","variant":"Terminal only","packages":[],
                "help_link":"https://demo.example/help"}"#,
        );
    });
    failing_fixture(&dir);
    let hermes = gm_core::starter_apps::HERMES_DESKTOP;
    crate::sandbox_ui::start(&ui.apps, hermes, gm_core::sandbox::Distro::ThisSystem);
    let d = unfinished(&ui);
    let form = failure_form(&ui);
    assert!(find_button(d.upcast_ref(), "agent-ask-failed-run").is_some());
    assert!(find_named::<gtk::Label>(d.upcast_ref(), "agent-privacy").is_some());
    assert!(!form.action.is_visible(), "no action before an answer");
    form.ask.emit_clicked();
    settle("the answer", || form.action.is_visible());
    assert_eq!(form.action.label().unwrap(), "Try “Terminal only”");
    let said = form.status.label();
    assert!(
        said.starts_with("The assistant says: The desktop app needs a C compiler"),
        "{said}"
    );
    assert!(said.contains("https://demo.example/help"), "{said}");
    // C2: the command, the failed line and the log, with the home as ~.
    let sent =
        std::fs::read_to_string(dir.join("assistant-fake/last-failure-request.txt")).unwrap();
    assert!(
        sent.contains("gyp ERR! stack Error: not found: make"),
        "{sent}"
    );
    assert!(sent.contains("\"variant\": \"Terminal only\""), "{sent}");
    assert!(sent.contains("--include-desktop"), "{sent}");
    assert!(
        !sent.contains(&dir.join("home").display().to_string()),
        "{sent}"
    );
    // C4: the button runs the other way, reviewed like any run.
    form.action.emit_clicked();
    settle("the other way's run", || {
        ui.apps
            .failure_form
            .borrow()
            .as_ref()
            .is_some_and(|f| f.work.command == gm_core::starter_apps::HERMES_TERMINAL)
    });
    let d = unfinished(&ui);
    d.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn the_assistant_can_add_only_checked_software_to_a_new_run() {
    let (ui, _, dir) = window_with_apps_then("failed-ask-add", "no-device\n", |dir| {
        failure_assistant(
            dir,
            r#"{"cause":"It needs cmake.","action":"add_packages","variant":"",
                "packages":["cmake","unfreeapp","made-up"],"help_link":"https://not-in-the-log.example"}"#,
        );
    });
    failing_fixture(&dir);
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    unfinished(&ui);
    let form = failure_form(&ui);
    form.ask.emit_clicked();
    settle("the answer", || form.action.is_visible());
    assert_eq!(form.action.label().unwrap(), "Try again with cmake");
    let said = form.status.label();
    assert!(
        said.contains("unfreeapp, made-up, which Gimbal OS doesn't have"),
        "{said}"
    );
    assert!(!said.contains("not-in-the-log"), "{said}");
    form.action.emit_clicked();
    settle("the run with cmake", || {
        ui.apps
            .failure_form
            .borrow()
            .as_ref()
            .is_some_and(|f| !Rc::ptr_eq(f, &form))
    });
    let again = ui.apps.failure_form.borrow().clone().unwrap();
    assert_eq!(again.work.command, DEMO_COMMAND);
    assert_eq!(
        again.work.extra_path,
        [std::path::PathBuf::from("/nix/store/fake-cmake-4.1/bin")]
    );
    // "Nothing Gimbal can do": the cause, no button.
    std::fs::write(
        dir.join("assistant-fake/failure.json"),
        r#"{"cause":"The download server was down.","action":"nothing","variant":"","packages":[],"help_link":""}"#,
    )
    .unwrap();
    again.ask.emit_clicked();
    settle("the answer", || again.status.label().contains("can't fix"));
    assert!(!again.action.is_visible());
    unfinished(&ui).emit_by_name::<()>("response", &[&"cancel"]);
}

/// M48: a stand-in installer that checks for its tools and stops, like
/// PengVIn's install.sh: it looks for two programs nobody has, prints the
/// apt line it wants run, and ends with code 12.
fn checking_fixture(dir: &std::path::Path) {
    sandbox_fixture_with(dir, "");
    let fx = dir.join("sandbox-fixture");
    std::fs::write(
        fx.join("trace"),
        "+ for tool in demo-shaderc demo-rustup\n+ command -v demo-shaderc\n+ command -v demo-rustup\n+ '[' -d /nonexistent ']'\n",
    )
    .unwrap();
    std::fs::write(
        fx.join("output"),
        "==> Checking\nInstall the shader tool: sudo apt install demo-shader-tools\nInstall Rustup first: https://rustup.rs\n",
    )
    .unwrap();
    std::fs::write(fx.join("ending"), "failed 12").unwrap();
    // Gimbal OS's software, as the lookup's stand-in: the shader tool's
    // package has another name and is found by searching; rustup's has
    // its own. Each `bin` folder holds its program.
    let fake = dir.join("assistant-fake");
    std::fs::create_dir_all(&fake).unwrap();
    for (pkg, prog) in [
        ("shaderc-pkg", "demo-shaderc"),
        ("demo-rustup", "demo-rustup"),
    ] {
        let bin = dir.join(format!("store/{pkg}/bin"));
        std::fs::create_dir_all(&bin).unwrap();
        gm_system::write_script(&bin.join(prog), "#!/bin/sh\n").unwrap();
    }
    std::fs::write(
        fake.join("known.json"),
        r#"{"shaderc-pkg":{"name":"shaderc-pkg-1","free":true,"broken":false},
            "demo-rustup":{"name":"demo-rustup-1.28","free":true,"broken":false},
            "wrong-pkg":{"name":"wrong-pkg-1","free":true,"broken":false}}"#,
    )
    .unwrap();
    std::fs::write(
        fake.join("bins.json"),
        format!(
            r#"{{"shaderc-pkg":"{}","demo-rustup":"{}","wrong-pkg":"{}"}}"#,
            dir.join("store/shaderc-pkg/bin").display(),
            dir.join("store/demo-rustup/bin").display(),
            dir.join("store/wrong-pkg/bin").display()
        ),
    )
    .unwrap();
    // The first result has no demo-shaderc program, so it doesn't count.
    std::fs::write(
        fake.join("search.json"),
        r#"{"demo-shaderc":[{"attr":"wrong-pkg","version":"1"},{"attr":"shaderc-pkg","version":"1"}],
            "demo-shader-tools":[{"attr":"shaderc-pkg","version":"1"}]}"#,
    )
    .unwrap();
}

fn unfinished_text(ui: &Ui) -> String {
    shown_text(unfinished(ui).upcast_ref())
}

#[gtk::test]
fn a_run_that_stops_for_its_tools_is_tried_again_with_them() {
    let (ui, _, dir) = window_with_apps("m48-rounds", "no-device\n");
    checking_fixture(&dir);
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::ThisSystem);
    let d = unfinished(&ui);
    let button: gtk::Button = find_named(d.upcast_ref(), "try-with-packages").unwrap();
    settle("the offer", || button.is_visible());
    assert_eq!(
        button.label().unwrap(),
        "Try again with shaderc-pkg and demo-rustup"
    );
    let offer: gtk::Label = find_named(d.upcast_ref(), "wanted-offer").unwrap();
    assert_eq!(
        offer.label(),
        "It looked for demo-shaderc and demo-rustup and asked for demo-shader-tools to be installed. Gimbal OS has them: shaderc-pkg and demo-rustup."
    );
    // A3: no error line in its logs, so what it said last.
    let stopped: gtk::Label = find_named(d.upcast_ref(), "stopped-with").unwrap();
    assert!(
        stopped
            .label()
            .ends_with("Install Rustup first: https://rustup.rs")
    );
    // AI is off: nothing about it (D16).
    let text = unfinished_text(&ui);
    assert!(!text.contains("assistant"), "{text}");

    // B2: round 2 has both on its PATH.
    button.emit_clicked();
    settle("round 2", || {
        ui.apps
            .unfinished
            .borrow()
            .as_ref()
            .is_some_and(|n| n != &d)
    });
    let w = ui.apps.last_work.borrow().clone().unwrap();
    assert_eq!(w.round, 2);
    assert_eq!(w.extra_packages, ["shaderc-pkg", "demo-rustup"]);
    assert_eq!(w.extra_path.len(), 2);
    // Still stopping with them: no new offer, and it says why.
    let d2 = unfinished(&ui);
    let offer: gtk::Label = find_named(d2.upcast_ref(), "wanted-offer").unwrap();
    settle("the second answer", || {
        offer.label().contains("already had")
    });
    let button: gtk::Button = find_named(d2.upcast_ref(), "try-with-packages").unwrap();
    assert!(!button.is_visible());

    // B3 + C1: Try again keeps them; once it finishes, the review lists
    // them ticked, and Install keeps the ticked ones.
    std::fs::remove_file(dir.join("sandbox-fixture/ending")).unwrap();
    d2.emit_by_name::<()>("response", &[&"again"]);
    let form = review(&ui);
    assert_eq!(form.work.round, 2);
    let needed: Vec<&str> = form.needed.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(needed, ["shaderc-pkg", "demo-rustup"]);
    assert!(form.needed.iter().all(|(_, c)| c.is_active()));
    form.needed[1].1.set_active(false);
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let apps = gm_system::installed(&dir).unwrap();
    let t = apps
        .translated
        .iter()
        .find(|t| t.id == "command-demo")
        .expect("the needed packages");
    assert_eq!(t.packages, ["shaderc-pkg"]);
}

#[gtk::test]
fn the_offer_stops_after_five_rounds_and_names_real_home_folders() {
    let (ui, _, dir) = window_with_apps("m48-limits", "no-device\n");
    checking_fixture(&dir);
    // D1: it looked for a folder the person has; the sandbox's home doesn't.
    std::fs::create_dir_all(dir.join("home/.demo-keys")).unwrap();
    // (Under /tmp, as tests are, a `[ -d … ]` check isn't counted, so the
    // folder comes from where it stopped, as Radicle's "no profile" does.)
    std::fs::write(
        dir.join("sandbox-fixture/trace"),
        "+ command -v demo-shaderc\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("sandbox-fixture/output"),
        format!(
            "Error: no identity found at {}/.demo-keys/identity\n",
            dir.join("home").display()
        ),
    )
    .unwrap();
    crate::sandbox_ui::start_with(
        &ui.apps,
        DEMO_COMMAND,
        gm_core::sandbox::Distro::ThisSystem,
        crate::sandbox_ui::Extra {
            path: vec![],
            packages: vec!["something-else".into()],
            round: gm_core::wanted::MAX_ROUNDS,
        },
    );
    let d = unfinished(&ui);
    let home: gtk::Label = find_named(d.upcast_ref(), "home-needed").unwrap();
    assert_eq!(
        home.label(),
        "It looked for ~/.demo-keys, which you have. The sandbox doesn't show installers your own folders, so this one can't finish here."
    );
    let offer: gtk::Label = find_named(d.upcast_ref(), "wanted-offer").unwrap();
    settle("the answer", || offer.label().contains("stopped offering"));
    let button: gtk::Button = find_named(d.upcast_ref(), "try-with-packages").unwrap();
    assert!(!button.is_visible());
    d.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn a_command_with_no_link_runs_in_the_sandbox_named_after_its_folder() {
    let (ui, _, dir) = window_with_apps("m48-no-link", "no-device\n");
    sandbox_fixture(&dir);
    // No command on the PATH, so the name comes from the command.
    std::fs::remove_file(dir.join("sandbox-fixture/home/.local/bin/demo")).unwrap();
    std::fs::remove_dir_all(dir.join("sandbox-fixture/home/.demo")).unwrap();
    std::fs::write(dir.join("sandbox-fixture/home/.demo-notes"), "x").unwrap();
    let cmd = "rad clone --scope followed rad:z2K8 PengVIn && ./PengVIn/install.sh";
    command_dialog(&ui, cmd);
    let unknown = ui.apps.unknown.borrow().clone().expect("the sandbox offer");
    assert!(
        unknown
            .body()
            .starts_with("From a command (no web link), so Gimbal can't match it"),
        "{}",
        unknown.body()
    );
    unknown.emit_by_name::<()>("response", &[&"sandbox"]);
    let form = review(&ui);
    assert_eq!(form.name(), "PengVIn");
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

// ---- M49: apps from a project's own flake ---------------------------------

const PENGVIN_URL: &str = "git+https://iris.radicle.network/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git";
const PENGVIN_REV: &str = "9293224623de3e6800214d2cdaad20cc475cdb5d";
const PENGVIN_NEW: &str = "6d2163310c9f7ae9d1e3b2e879c561ee0ae8510c";
const PENGVIN_CMD: &str = "PATH=\"$HOME/.radicle/bin:$PATH\" rad clone --scope followed --timeout 90s --signed-refs-feature-level parent rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b PengVIn && ./PengVIn/install.sh";

fn meta(rev: &str, when: u64) -> serde_json::Value {
    serde_json::json!({
        "description": "PengVIn: the title on Linux over patched RADV",
        "lastModified": when,
        "locked": {"rev": rev, "narHash": "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY="}
    })
}

/// PengVIn's flake as the stand-in: its answers (from the real ones, Dec
/// 18), a built package with one program and no menu entry, and its
/// branches. `build_ok` false makes every build fail.
fn flake_fixture(dir: &std::path::Path, build_ok: bool) {
    let fake = dir.join("flake-fake");
    std::fs::create_dir_all(&fake).unwrap();
    let out = dir.join("store/pengvin-0.3.0");
    std::fs::create_dir_all(out.join("bin")).unwrap();
    gm_system::write_script(&out.join("bin/pengvin"), "#!/bin/sh\n").unwrap();
    let show = serde_json::json!({"packages":{"x86_64-linux":{
        "pengvin":{"description":"PengVIn runner","name":"pengvin-0.3.0","type":"derivation"},
        "default":{"description":"PengVIn runner","name":"pengvin-0.3.0","type":"derivation"}}}});
    let locked = |rev: &str| format!("{PENGVIN_URL}?rev={rev}");
    std::fs::write(
        fake.join("metadata.json"),
        serde_json::json!({
            PENGVIN_URL: meta(PENGVIN_REV, 1797625735),
            format!("{PENGVIN_URL}?ref=unstable"): meta(PENGVIN_NEW, 1797700000),
            "git+https://codeberg.org/o/plain": "noflake",
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        fake.join("show.json"),
        serde_json::json!({ locked(PENGVIN_REV): show, locked(PENGVIN_NEW): show }).to_string(),
    )
    .unwrap();
    let result = if build_ok {
        out.display().to_string()
    } else {
        "fail".into()
    };
    std::fs::write(
        fake.join("build.json"),
        serde_json::json!({
            format!("{}#default", locked(PENGVIN_REV)): result,
            format!("{}#pengvin", locked(PENGVIN_NEW)): result,
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        fake.join("branches.json"),
        serde_json::json!({"https://iris.radicle.network/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git": ["main", "unstable"]})
            .to_string(),
    )
    .unwrap();
}

fn flake_choice(ui: &Ui) -> adw::AlertDialog {
    settle("the flake choice", || {
        ui.apps.flake_choice.borrow().is_some()
    });
    ui.apps.flake_choice.borrow().clone().unwrap()
}

fn flake_review(ui: &Ui) -> Rc<crate::flake_ui::ReviewForm> {
    settle("the flake review", || {
        ui.apps.flake_review.borrow().is_some()
    });
    ui.apps.flake_review.borrow().clone().unwrap()
}

#[gtk::test]
fn pengvins_command_installs_from_its_own_flake() {
    let (ui, _, dir) = window_with_apps("m49-install", "no-device\n");
    flake_fixture(&dir, true);
    command_dialog(&ui, PENGVIN_CMD);
    // A2: its own recipe first (no NixOS version), the script as the other way.
    let choice = flake_choice(&ui);
    assert_eq!(choice.heading().unwrap(), "“PengVIn” has its own recipe");
    let flake: adw::ActionRow = find_named(choice.upcast_ref(), "flake-choice-flake").unwrap();
    assert_eq!(
        flake.subtitle().unwrap(),
        "Builds on this computer from the project's own recipe. Not checked by NixOS."
    );
    assert!(find_named::<adw::ActionRow>(choice.upcast_ref(), "flake-choice-script").is_some());
    assert!(find_named::<adw::ActionRow>(choice.upcast_ref(), "flake-choice-nixos").is_none());
    assert!(shown_text(choice.upcast_ref()).contains("Radicle's own signature check isn't done"));
    choice.emit_by_name::<()>("response", &[&"continue"]);
    // B4, C1: built here, then the review.
    let r = flake_review(&ui);
    assert_eq!(r.dialog.heading().unwrap(), "Install “PengVIn”?");
    let text = shown_text(r.dialog.upcast_ref());
    assert!(
        r.dialog
            .body()
            .starts_with("Built here in under a minute. Adds 45 MB"),
        "{}",
        r.dialog.body()
    );
    assert!(
        text.contains("From iris.radicle.network · PengVIn"),
        "{text}"
    );
    assert!(text.contains("Written by the project's developers. NixOS hasn't checked it."));
    assert!(text.contains("Radicle's own signature check isn't done here"));
    assert!(!text.contains("its own settings"), "no nixConfig here");
    // C2: no menu entry in the package, so Gimbal offers one.
    assert!(r.menu.as_ref().unwrap().is_active());
    assert_eq!(r.programs, ["pengvin"]);
    r.menu_args.set_text("gui");
    r.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let apps = gm_system::installed(&dir).unwrap();
    let f = apps.flake("flake-pengvin").expect("installed");
    assert_eq!(f.url, PENGVIN_URL);
    assert_eq!(f.rev, PENGVIN_REV);
    assert_eq!(f.attr, "default");
    assert_eq!(f.last_modified, 1797625735);
    let m = f.menu.as_ref().unwrap();
    assert_eq!(
        (m.name.as_str(), m.program.as_str()),
        ("PengVIn", "pengvin")
    );
    assert_eq!(m.args, ["gui"]);
    assert!(app_titles(&ui).contains(&"PengVIn".to_string()));
}

#[gtk::test]
fn a_repo_without_a_flake_goes_to_the_sandbox_offer() {
    let (ui, _, dir) = window_with_apps("m49-noflake", "no-device\n");
    flake_fixture(&dir, true);
    command_dialog(
        &ui,
        "git clone https://codeberg.org/o/plain.git && ./plain/install.sh",
    );
    settle("the sandbox offer", || ui.apps.unknown.borrow().is_some());
    assert!(ui.apps.flake_choice.borrow().is_none());
}

#[gtk::test]
fn a_flake_that_doesnt_build_changes_nothing() {
    let (ui, _, dir) = window_with_apps("m49-fails", "no-device\n");
    flake_fixture(&dir, false);
    command_dialog(&ui, "rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b");
    let choice = flake_choice(&ui);
    // From the description, as there's no folder in a bare id.
    assert_eq!(choice.heading().unwrap(), "“PengVIn” has its own recipe");
    assert!(find_named::<adw::ActionRow>(choice.upcast_ref(), "flake-choice-script").is_none());
    choice.emit_by_name::<()>("response", &[&"continue"]);
    settle("the failed dialog", || {
        ui.apps.flake_failed.borrow().is_some()
    });
    let d = ui.apps.flake_failed.borrow().clone().unwrap();
    assert_eq!(d.heading().unwrap(), "PengVIn didn't build");
    assert!(
        d.body()
            .starts_with("Nothing on your computer has changed. The build said: error: builder"),
        "{}",
        d.body()
    );
    assert!(
        d.body().contains("flake-logs/flake-pengvin-"),
        "{}",
        d.body()
    );
    assert!(gm_system::installed(&dir).unwrap().flakes.is_empty());
    d.emit_by_name::<()>("response", &[&"ok"]);
}

#[gtk::test]
fn stop_stops_a_flake_build() {
    let (ui, _, dir) = window_with_apps("m49-stop", "no-device\n");
    flake_fixture(&dir, true);
    command_dialog(&ui, "rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b");
    flake_choice(&ui).emit_by_name::<()>("response", &[&"continue"]);
    settle("the build", || ui.apps.flake_build.borrow().is_some());
    let b = ui.apps.flake_build.borrow().clone().unwrap();
    assert!(
        b.dialog
            .body()
            .contains("Nothing on your computer changes yet")
    );
    b.dialog.emit_by_name::<()>("response", &[&"stop"]);
    assert!(b.cancel.is_cancelled());
    settle("the stopped dialog", || {
        ui.apps.flake_failed.borrow().is_some()
    });
    let d = ui.apps.flake_failed.borrow().clone().unwrap();
    assert_eq!(d.heading().unwrap(), "You stopped PengVIn's build");
    assert!(ui.apps.flake_review.borrow().is_none());
    assert!(gm_system::installed(&dir).unwrap().flakes.is_empty());
}

#[gtk::test]
fn a_flake_app_updates_by_commit_and_follows_a_branch() {
    let (ui, _, dir) = window_with_apps_then("m49-update", "no-device\n", |dir| {
        let entry = gm_core::apps::FlakeApp {
            id: "flake-pengvin".into(),
            name: "PengVIn".into(),
            url: PENGVIN_URL.into(),
            r#ref: String::new(),
            rev: "0000000000000000000000000000000000000001".into(),
            nar_hash: "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY=".into(),
            last_modified: 1797000000,
            attr: "pengvin".into(),
            menu: Some(gm_core::apps::FlakeMenu {
                name: "PengVIn".into(),
                program: "pengvin".into(),
                args: vec!["gui".into()],
                icon: String::new(),
            }),
            instead_of: String::new(),
        };
        let apps = gm_core::apps::Apps {
            flakes: vec![entry],
            ..Default::default()
        };
        std::fs::write(dir.join("apps.json"), apps.to_json()).unwrap();
    });
    flake_fixture(&dir, true);
    // The default branch has a later commit; the stand-in builds only the
    // `pengvin` package at the new one, so the update keeps its package.
    std::fs::write(
        dir.join("flake-fake/build.json"),
        serde_json::json!({
            format!("{PENGVIN_URL}?rev={PENGVIN_REV}#pengvin"): dir.join("store/pengvin-0.3.0").display().to_string(),
            format!("{PENGVIN_URL}?rev={PENGVIN_NEW}#pengvin"): dir.join("store/pengvin-0.3.0").display().to_string(),
        })
        .to_string(),
    )
    .unwrap();
    // D1: the check says a later commit is there.
    crate::pinned_ui::check_pinned(&ui.apps, "flake-pengvin".into(), "PengVIn".into());
    settle("the check", || {
        ui.apps.pinned_checks.borrow().contains_key("flake-pengvin")
    });
    let line = ui.apps.pinned_checks.borrow()["flake-pengvin"].check.line();
    assert_eq!(line, "Update available: 0000000 → 9293224");
    assert_eq!(
        crate::flake_ui::found_versions(&ui.apps)
            .get("flake-pengvin")
            .map(String::as_str),
        Some("9293224")
    );
    // D3: built, reviewed as an update, installed; the menu entry stays.
    crate::flake_ui::update(&ui.apps, "flake-pengvin");
    let r = flake_review(&ui);
    assert_eq!(r.dialog.heading().unwrap(), "Update “PengVIn”?");
    assert!(r.menu.is_none(), "an update keeps its menu entry");
    r.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let f = gm_system::installed(&dir).unwrap().flakes[0].clone();
    assert_eq!(f.rev, PENGVIN_REV);
    assert_eq!(f.menu.unwrap().args, ["gui"]);
    // D4: follow `unstable`: its newest commit.
    crate::flake_ui::follow_branch(&ui.apps, "flake-pengvin");
    settle("the branch list", || {
        ui.apps.flake_branch.borrow().is_some()
    });
    let d = ui.apps.flake_branch.borrow().clone().unwrap();
    let drop = d
        .extra_child()
        .unwrap()
        .downcast::<gtk::DropDown>()
        .unwrap();
    assert_eq!(drop.selected(), 0, "main first");
    drop.set_selected(1);
    d.emit_by_name::<()>("response", &[&"follow"]);
    let r = flake_review(&ui);
    assert!(shown_text(r.dialog.upcast_ref()).contains("branch unstable"));
    r.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let f = gm_system::installed(&dir).unwrap().flakes[0].clone();
    assert_eq!(
        (f.r#ref.as_str(), f.rev.as_str()),
        ("unstable", PENGVIN_NEW)
    );
}

#[gtk::test]
fn a_rewritten_history_isnt_offered() {
    let f = gm_core::apps::FlakeApp {
        id: "flake-x".into(),
        name: "X".into(),
        url: PENGVIN_URL.into(),
        r#ref: String::new(),
        rev: PENGVIN_NEW.into(),
        nar_hash: "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY=".into(),
        last_modified: 1797700000,
        attr: "default".into(),
        menu: None,
        instead_of: String::new(),
    };
    let m = gm_core::flake::parse_metadata(&meta(PENGVIN_REV, 1797625735).to_string()).unwrap();
    let r = crate::flake_ui::check_result(&f, &m);
    assert!(
        r.check.line().contains("rewrote its history"),
        "{}",
        r.check.line()
    );
    let same = gm_core::flake::parse_metadata(&meta(PENGVIN_NEW, 1797700000).to_string()).unwrap();
    assert_eq!(
        crate::flake_ui::check_result(&f, &same).check.line(),
        "Up to date (6d21633)"
    );
}

#[gtk::test]
fn the_welcome_offers_hermes_as_a_desktop_app_or_terminal_only() {
    let (ui, _, _dir) = window_with_apps_then("welcome-hermes-ways", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    let drop = w
        .rows
        .borrow()
        .iter()
        .find(|r| r.app.id == "hermes")
        .and_then(|r| r.variant.clone())
        .expect("Hermes's dropdown");
    assert_eq!(drop.widget_name(), "wl-variant-hermes");
    assert_eq!(drop.selected(), 0, "the desktop app by default");
    let labels: Vec<String> = (0..2)
        .map(|i| {
            drop.model()
                .unwrap()
                .item(i)
                .and_downcast::<gtk::StringObject>()
                .unwrap()
                .string()
                .to_string()
        })
        .collect();
    assert_eq!(labels, ["Desktop app", "Terminal only"]);
    assert_eq!(crate::welcome::picked_variant(&w, "hermes"), 0);
    drop.set_selected(1);
    assert_eq!(crate::welcome::picked_variant(&w, "hermes"), 1);
    // Only Hermes has one.
    let others = w
        .rows
        .borrow()
        .iter()
        .filter(|r| r.app.id != "hermes" && r.variant.is_some())
        .count();
    assert_eq!(others, 0);
}

#[gtk::test]
fn the_sandbox_offer_says_which_way_hermes_installs() {
    let (ui, _, dir) = window_with_apps("cmd-way", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), COMMAND_INDEX).unwrap();
    for (command, says) in [
        (gm_core::starter_apps::HERMES_DESKTOP, "desktop app"),
        (
            gm_core::starter_apps::HERMES_TERMINAL,
            "only the hermes command",
        ),
    ] {
        crate::apps_page::check_command_named(&ui.apps, command, "Hermes Agent");
        let unknown = ui.apps.unknown.borrow().clone().expect("the sandbox offer");
        assert_eq!(
            unknown.heading().unwrap(),
            "Install Hermes Agent? Its installer runs in a sandbox first"
        );
        assert!(unknown.body().contains(says), "{}", unknown.body());
        unknown.emit_by_name::<()>("response", &[&"cancel"]);
    }
}

#[test]
fn the_welcome_says_how_a_command_app_didnt_install() {
    use crate::welcome::command_failure;
    use gm_core::sandbox::Ending;
    let log = std::path::Path::new("/tmp/x.log");
    assert_eq!(command_failure(None, None), "its installer didn't run.");
    assert_eq!(
        command_failure(Some(Ending::Finished), Some(log)),
        "you chose not to install it."
    );
    assert_eq!(
        command_failure(Some(Ending::Stopped), Some(log)),
        "you stopped its installer. Nothing changed; try again from the Store."
    );
    assert_eq!(
        command_failure(Some(Ending::Failed(1)), Some(log)),
        "its installer didn't finish. Nothing changed. Its output is in /tmp/x.log."
    );
    // Hermes installed: what to do next, since its own setup was skipped.
    let hermes = gm_core::starter_apps::by_id("hermes").unwrap();
    let way = hermes
        .variant_of(gm_core::starter_apps::HERMES_DESKTOP)
        .unwrap();
    assert_eq!(
        crate::welcome::AppState::DoneOpenIt(way.next).words(),
        "Installed · open Hermes Agent from your apps to set it up"
    );
}

// ---- Saved choices (P6c3c) ------------------------------------------------

const DEMO_COMMAND: &str = "curl -fsSL https://demo.example/install.sh | bash";
const NGINX_LINE: &str = "sudo apt-get install -y nginx libfoo1";

fn saved_choices(dir: &std::path::Path) -> gm_core::choices::Choices {
    gm_system::sandbox::read_choices(&crate::apps_page::Source::Fake(dir.to_path_buf()).places())
        .unwrap()
}

fn write_choices(dir: &std::path::Path, choices: &[(&str, Vec<gm_core::choices::Pick>)]) {
    let mut c = gm_core::choices::Choices::default();
    for (line, picks) in choices {
        c.upsert(gm_core::choices::Choice {
            line: line.to_string(),
            picks: picks.clone(),
            from: "demo.example/install.sh".into(),
            saved: "2026-12-01".into(),
        });
    }
    gm_system::sandbox::write_choices(
        &crate::apps_page::Source::Fake(dir.to_path_buf()).places(),
        &c,
    )
    .unwrap();
}

fn pick(kind: gm_core::choices::Kind, value: &str) -> gm_core::choices::Pick {
    gm_core::choices::Pick::new(kind, value)
}

#[gtk::test]
fn an_assistant_pick_is_saved_and_used_again_without_asking() {
    use gm_core::choices::Kind;
    let (ui, _, dir) = window_with_apps("choices-saved", "no-device\n");
    assistant_fixture(&dir, true);
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::Ubuntu);
    let form = review(&ui);
    assert!(form.saved.is_empty());
    form.ask.clone().unwrap().emit_clicked();
    settle("the suggestions", || !form.suggestions.borrow().is_empty());
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok, "the recipe");
    settle("the choice to be saved", || !saved_choices(&dir).is_empty());
    let c = saved_choices(&dir);
    // Only the recorded line; the assistant's Docker line wasn't recorded.
    assert_eq!(c.len(), 1);
    assert_eq!(c.choices[0].line, NGINX_LINE);
    assert_eq!(
        c.choices[0].picks,
        [pick(Kind::Package, "nginx"), pick(Kind::Library, "libfoo")]
    );
    assert_eq!(c.choices[0].from, "demo.example/install.sh");
    settle("the copy", || {
        ui.apps.note.label().starts_with("Installed demo")
    });

    // Remove the packages, then run the same command again.
    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Remove("command-demo".into()),
    );
    assert!(finish(&ui).ok);
    std::fs::remove_file(dir.join("assistant-fake/last-request.txt")).unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::Ubuntu);
    settle("the second review", || {
        ui.apps
            .review
            .borrow()
            .as_ref()
            .is_some_and(|f| !Rc::ptr_eq(f, &form))
    });
    let again = review(&ui);
    assert_eq!(again.saved.len(), 1, "Your choice");
    assert!(again.saved[0].1.is_active());
    assert_eq!(
        again.translation.unknown(),
        ["sudo mv demo /usr/local/bin/demo"]
    );
    assert_eq!(again.unsettled.len(), 1);
    again.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let apps = gm_system::installed(&dir).unwrap();
    let t = apps.translated("command-demo").unwrap();
    assert_eq!(t.packages, ["nginx"]);
    assert_eq!(t.libraries, ["libfoo"]);
    assert!(
        !dir.join("assistant-fake/last-request.txt").exists(),
        "the assistant wasn't asked"
    );
    // Used again: still one choice, with the day it was first chosen.
    let c2 = saved_choices(&dir);
    assert_eq!(c2.len(), 1);
    assert_eq!(c2.choices[0].saved, c.choices[0].saved);
}

#[gtk::test]
fn with_ai_off_saved_choices_apply_and_choose_works() {
    use gm_core::choices::Kind;
    let (ui, _, dir) = window_with_apps("choices-ai-off", "no-device\n");
    assistant_fixture(&dir, false);
    write_choices(
        &dir,
        &[(
            "apt-get install libfoo1 nginx",
            vec![pick(Kind::Package, "nginx")],
        )],
    );
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::Ubuntu);
    let form = review(&ui);
    assert!(form.ask.is_none());
    assert_eq!(form.saved.len(), 1, "matched despite order and sudo");
    assert_eq!(form.saved[0].0.saved, "2026-12-01");
    assert_eq!(form.unsettled.len(), 1);
    assert_vanilla(&ui, "the review with a saved choice");

    // Choose… for the line nothing settles.
    let u = &form.unsettled[0];
    assert_eq!(u.line, "sudo mv demo /usr/local/bin/demo");
    assert!(!u.check.is_visible());
    u.button.emit_clicked();
    settle("the Choose dialog", || ui.apps.choose.borrow().is_some());
    let choose = ui.apps.choose.borrow().clone().unwrap();
    assert_eq!(choose.entry.text(), "", "no apt packages on this line");
    assert!(
        choose.recipes.iter().any(|(id, _)| id == "docker"),
        "Gimbal's recipes are listed"
    );
    choose.entry.set_text("foo");
    choose.entry.emit_by_name::<()>("activate", &[]);
    settle("the search", || !choose.found.borrow().is_empty());
    assert_vanilla(&ui, "the Choose dialog");
    {
        let found = choose.found.borrow();
        assert_eq!(found[0].0, "libfoo");
        found[0].1.set_active(true);
        found[0].2.set_selected(1);
    }
    choose.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the choice", || !u.picks.borrow().is_empty());
    assert!(u.check.is_visible() && u.check.is_active());
    assert_eq!(
        u.row.subtitle().unwrap(),
        "Your choice: libfoo (libraries for prebuilt programs)"
    );
    assert_eq!(u.button.label().unwrap(), "Change…");

    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let apps = gm_system::installed(&dir).unwrap();
    let t = apps.translated("command-demo").unwrap();
    assert_eq!(t.packages, ["nginx"]);
    assert_eq!(t.libraries, ["libfoo"]);
    settle("the choices to be saved", || saved_choices(&dir).len() == 2);
    let c = saved_choices(&dir);
    let mv = c.find("sudo mv demo /usr/local/bin/demo").unwrap();
    assert_eq!(mv.picks, [pick(Kind::Library, "libfoo")]);
    assert_eq!(c.find(NGINX_LINE).unwrap().saved, "2026-12-01");
}

#[gtk::test]
fn a_saved_choice_that_no_longer_checks_goes_back_to_cant_do() {
    use gm_core::choices::Kind;
    let (ui, _, dir) = window_with_apps("choices-refused", "no-device\n");
    assistant_fixture(&dir, false);
    write_choices(
        &dir,
        &[(NGINX_LINE, vec![pick(Kind::Package, "unfreeapp")])],
    );
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::Ubuntu);
    let form = review(&ui);
    assert!(form.saved.is_empty());
    assert_eq!(form.unsettled.len(), 2);
    let nginx = form
        .unsettled
        .iter()
        .find(|u| u.line == NGINX_LINE)
        .unwrap();
    assert_eq!(
        nginx.row.subtitle().unwrap(),
        "Your earlier choice can't be used: unfreeapp-1 isn't free software."
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert_eq!(saved_choices(&dir).len(), 1, "kept, not forgotten");
}

#[gtk::test]
fn a_failed_install_saves_no_choice() {
    use gm_core::choices::Kind;
    let (ui, _, dir) = window_with_apps("choices-failed", "no-device\n");
    assistant_fixture(&dir, false);
    let known = dir.join("assistant-fake/known.json");
    let text = std::fs::read_to_string(&known).unwrap().replacen(
        '{',
        r#"{"failsbuild":{"name":"failsbuild-1","free":true,"broken":false},"#,
        1,
    );
    std::fs::write(&known, text).unwrap();
    std::fs::write(
        dir.join("assistant-fake/search.json"),
        r#"{"nginx":[{"attr":"failsbuild","version":"1","description":"Doesn't build"}]}"#,
    )
    .unwrap();
    crate::sandbox_ui::start(&ui.apps, DEMO_COMMAND, gm_core::sandbox::Distro::Ubuntu);
    let form = review(&ui);
    let u = form
        .unsettled
        .iter()
        .find(|u| u.line == NGINX_LINE)
        .unwrap();
    u.button.emit_clicked();
    settle("the Choose dialog", || ui.apps.choose.borrow().is_some());
    let choose = ui.apps.choose.borrow().clone().unwrap();
    assert_eq!(choose.entry.text(), "nginx libfoo1", "the line's packages");
    settle("the search", || !choose.found.borrow().is_empty());
    choose.found.borrow()[0].1.set_active(true);
    choose.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the choice", || !u.picks.borrow().is_empty());
    assert_eq!(u.picks.borrow()[0], pick(Kind::Package, "failsbuild"));
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(!finish(&ui).ok);
    for _ in 0..20 {
        glib::MainContext::default().iteration(false);
    }
    assert!(saved_choices(&dir).is_empty());
}

#[gtk::test]
fn saved_choices_are_listed_in_the_library_and_forgotten() {
    use gm_core::choices::Kind;
    let (ui, _, dir) = window_with_apps("choices-forget", "no-device\n");
    crate::sandbox_ui::refresh_home(&ui.apps);
    assert!(!ui.apps.home_group.is_visible(), "nothing yet");
    write_choices(
        &dir,
        &[
            (NGINX_LINE, vec![pick(Kind::Package, "nginx")]),
            (
                "sudo apt-get install -y libvips42",
                vec![pick(Kind::Library, "vips")],
            ),
        ],
    );
    crate::sandbox_ui::refresh_home(&ui.apps);
    assert!(ui.apps.home_group.is_visible(), "shown for saved choices");
    assert_eq!(home_titles(&ui), ["Saved choices (2)"]);
    rows(&ui.apps.home_list)[0].emit_by_name::<()>("activated", &[]);
    settle("the list", || ui.apps.choices_dialog.borrow().is_some());
    let dialog = ui.apps.choices_dialog.borrow().clone().unwrap();
    assert_vanilla(&ui, "the saved choices");
    find_button(dialog.upcast_ref(), "forget-choice-1")
        .unwrap()
        .emit_clicked();
    let c = saved_choices(&dir);
    assert_eq!(c.len(), 1);
    assert!(c.find("apt-get install libvips42").is_none());
    assert_eq!(home_titles(&ui), ["Saved choices (1)"]);
    find_button(dialog.upcast_ref(), "forget-choice-0")
        .unwrap()
        .emit_clicked();
    assert!(saved_choices(&dir).is_empty());
    assert!(!ui.apps.home_group.is_visible());
    dialog.emit_by_name::<()>("response", &[&"close"]);
    assert!(ui.apps.choices_dialog.borrow().is_none());
}

// ---- Smarter .deb imports (P5f) -------------------------------------------

/// A `.deb` like Proton VPN's: only an apt source and its keyring.
fn apt_source_deb(dir: &std::path::Path, package: &str, summary: &str) -> PathBuf {
    let root = dir.join(format!("build-{package}"));
    std::fs::create_dir_all(root.join("DEBIAN")).unwrap();
    std::fs::create_dir_all(root.join("etc/apt/sources.list.d")).unwrap();
    std::fs::create_dir_all(root.join("usr/share/keyrings")).unwrap();
    std::fs::write(
        root.join("DEBIAN/control"),
        format!("Package: {package}\nVersion: 1.0.10\nArchitecture: all\nMaintainer: Example AG <apt@example.com>\nDescription: {summary}\n The package repository.\n"),
    )
    .unwrap();
    std::fs::write(
        root.join(format!("etc/apt/sources.list.d/{package}.sources")),
        "Types: deb\nURIs: https://repo.example.com/apt\n",
    )
    .unwrap();
    std::fs::write(
        root.join(format!("usr/share/keyrings/{package}.gpg")),
        "key",
    )
    .unwrap();
    let out = dir.join(format!("{package}_1.0.10_all.deb"));
    assert!(
        std::process::Command::new("dpkg-deb")
            .args(["--build", "--root-owner-group"])
            .arg(&root)
            .arg(&out)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    out
}

const P5F_INDEX: &str = r#"{"version":1,
  "apps":{"tool-app":{"attr":"tool-app","name":"Tool App","version":"3.0","description":"A tool"}},
  "commands":{},
  "recipes":{
    "proton-vpn":{"name":"Proton VPN","summary":"Proton's VPN app, from NixOS.","changes":["Install the Proton VPN app"],
      "packages":["protonvpn-stable-release"],"debNote":"Proton's .deb only adds its download source for Ubuntu; there's no app in it."},
    "mullvad-vpn":{"name":"Mullvad VPN","summary":"Mullvad's VPN app.","changes":["Install the Mullvad VPN app","Run its background service (mullvad-daemon)"],
      "packages":["mullvad-vpn"],"debNote":"Without the setup, Mullvad VPN can't connect: it needs its background service (mullvad-daemon), which the .deb doesn't run here."},
    "tool-setup":{"name":"Tool App (set up)","summary":"The tool with its service.","changes":["Run the tool's service"],
      "packages":["tool-app"]}}}"#;

/// The preview's choice rows, top to bottom: (title, subtitle).
fn choice_rows(form: &crate::apps_page::PreviewForm) -> Vec<(String, String)> {
    let content = form.dialog.extra_child().unwrap();
    rows_in(&content)
        .into_iter()
        .filter(|r| r.activatable_widget().is_some())
        .map(|r| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[gtk::test]
fn an_apt_source_deb_offers_the_recipe_instead() {
    let (ui, _, dir) = window_with_apps("p5f-apt-recipe", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), P5F_INDEX).unwrap();
    let file = apt_source_deb(
        &dir,
        "protonvpn-stable-release",
        "Proton VPN stable release",
    );
    let form = preview(&ui, &file);
    assert!(form.apt_only);
    assert_eq!(
        form.dialog.heading().unwrap(),
        "Set up “Proton VPN” instead?"
    );
    assert!(
        form.use_deb.is_none(),
        "nothing to install from the file itself"
    );
    assert!(form.use_recipe.as_ref().unwrap().is_active());
    assert!(form.dialog.is_response_enabled("install"));
    assert_eq!(form.dialog.response_label("install"), "Set up");
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let apps = gm_system::installed(&dir).unwrap();
    assert!(apps.recipe("proton-vpn").is_some());
    assert!(apps.debs.is_empty());
}

#[gtk::test]
fn an_apt_source_deb_gimbal_doesnt_know_offers_a_search() {
    let (ui, _, dir) = window_with_apps("p5f-apt-search", "no-device\n");
    let file = apt_source_deb(&dir, "example-vpn-release", "Example VPN stable release");
    let form = preview(&ui, &file);
    assert_eq!(form.dialog.heading().unwrap(), "This file has no app in it");
    assert!(!form.dialog.has_response("install"));
    assert!(form.dialog.has_response("search"));
    let text = form.dialog.extra_child().unwrap();
    assert!(
        rows_in(&text).is_empty() || choice_rows(&form).is_empty(),
        "no choices"
    );
    form.dialog.emit_by_name::<()>("response", &[&"search"]);
    assert_eq!(ui.tabs.visible_child_name().unwrap(), "store");
    assert_eq!(ui.apps.search.entry.text(), "Example VPN");
    assert!(gm_system::installed(&dir).unwrap().debs.is_empty());
}

#[gtk::test]
fn a_deb_a_recipe_provides_defaults_to_the_recipe_and_says_what_the_deb_lacks() {
    let (ui, _, dir) = window_with_apps("p5f-recipe", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), P5F_INDEX).unwrap();
    let file = deb(&dir, "mullvad-vpn", "2026.5", "amd64", false);
    let form = preview(&ui, &file);
    assert_eq!(
        form.dialog.heading().unwrap(),
        "“Mullvad VPN” needs setup a .deb can't do"
    );
    let rows = choice_rows(&form);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "Set up by Gimbal — Mullvad VPN · Recommended");
    assert!(
        rows[0].1.ends_with(
            "It will: install the Mullvad VPN app; run its background service (mullvad-daemon)."
        ),
        "{}",
        rows[0].1
    );
    assert!(rows[1].0.starts_with("This .deb — 2026.5"));
    assert!(
        rows[1]
            .1
            .starts_with("Without the setup, Mullvad VPN can't connect")
    );
    assert!(form.use_recipe.as_ref().unwrap().is_active());
    // The .deb is still a choice.
    form.use_deb.as_ref().unwrap().set_active(true);
    assert_eq!(form.dialog.response_label("install"), "Install");
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    assert!(
        gm_system::installed(&dir)
            .unwrap()
            .deb("mullvad-vpn")
            .is_some()
    );
}

#[gtk::test]
fn the_nixos_version_comes_first_then_the_recipe_then_the_deb() {
    let (ui, _, dir) = window_with_apps("p5f-order", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), P5F_INDEX).unwrap();
    let file = deb(&dir, "tool-app", "2.0", "amd64", false);
    let form = preview(&ui, &file);
    let rows = choice_rows(&form);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].0, "NixOS version — 3.0 · Recommended");
    assert_eq!(
        rows[1].0, "Set up by Gimbal — Tool App (set up)",
        "no second Recommended"
    );
    assert!(rows[2].0.starts_with("This .deb — 2.0"));
    assert!(form.use_nix.as_ref().unwrap().is_active());
    form.use_recipe.as_ref().unwrap().set_active(true);
    assert_eq!(form.dialog.response_label("install"), "Set up");
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    assert!(
        gm_system::installed(&dir)
            .unwrap()
            .recipe("tool-setup")
            .is_some()
    );
}

#[gtk::test]
fn try_compatibility_mode_and_back() {
    let (ui, _, dir) = window_with_apps("p5f-mode", "no-device\n");
    for name in ["hello-app", "no-fhs"] {
        let file = deb(&dir, name, "1.0", "amd64", false);
        preview(&ui, &file)
            .dialog
            .emit_by_name::<()>("response", &[&"install"]);
        assert!(finish(&ui).ok);
    }
    settle("the index", || ui.apps.search.index.borrow().is_some());
    let ap = open_installed(&ui, "hello-app for tests");
    find_button(ap.kinds.upcast_ref(), "deb-mode-compat")
        .expect("Try compatibility mode")
        .emit_clicked();
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "hello-app for tests now runs in compatibility mode. Updates keep it that way."
    );
    let d = gm_system::installed(&dir)
        .unwrap()
        .deb("hello-app")
        .cloned()
        .unwrap();
    assert!(d.mode == gm_core::apps::Mode::Fhs && d.mode_chosen);
    settle("Back to normal mode", || {
        find_button(ap.kinds.upcast_ref(), "deb-mode-normal").is_some()
    });
    assert!(ap.kinds.first_child().is_some());
    find_button(ap.kinds.upcast_ref(), "deb-mode-normal")
        .unwrap()
        .emit_clicked();
    assert!(finish(&ui).ok);
    let d = gm_system::installed(&dir)
        .unwrap()
        .deb("hello-app")
        .cloned()
        .unwrap();
    assert!(d.mode == gm_core::apps::Mode::Patch && !d.mode_chosen);
    back(&ui);

    // One that doesn't build that way: nothing changes, the log stays open.
    let ap = open_installed(&ui, "no-fhs for tests");
    find_button(ap.kinds.upcast_ref(), "deb-mode-compat")
        .unwrap()
        .emit_clicked();
    let o = finish(&ui);
    assert!(!o.ok);
    assert!(o.message.starts_with("Couldn't switch no-fhs"));
    let d = gm_system::installed(&dir)
        .unwrap()
        .deb("no-fhs")
        .cloned()
        .unwrap();
    assert_eq!(d.mode, gm_core::apps::Mode::Patch);
}

// ---- Agent settings (D16) --------------------------------------------------

/// Every widget under `w`, depth first.
fn all_widgets(w: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    out.push(w.clone());
    let mut child = w.first_child();
    while let Some(c) = child {
        all_widgets(&c, out);
        child = c.next_sibling();
    }
}

/// Whether `w` is `of` or inside it.
fn within(w: &gtk::Widget, of: &gtk::Widget) -> bool {
    w == of || w.is_ancestor(of)
}

/// D16 (AG5): with AI off, no agentic widget exists anywhere in the window
/// (every tab, page and open dialog) outside the AI tab (AI1), and no shown
/// text mentions the assistant or AI.
fn assert_vanilla(ui: &Ui, place: &str) {
    let mut widgets = Vec::new();
    all_widgets(ui.window.upcast_ref(), &mut widgets);
    let ai_tab: &gtk::Widget = &ui.ai.root;
    let results: &gtk::Widget = ui.results.upcast_ref();
    let shown = |w: &gtk::Widget| {
        let mut cur = Some(w.clone());
        while let Some(c) = cur {
            if !c.is_visible() {
                return false;
            }
            cur = c.parent();
        }
        true
    };
    let mut checked = 0;
    for w in widgets {
        if within(&w, ai_tab) {
            continue;
        }
        // Project Maya's update row (HANDOFF-20) quotes Maya's own release
        // notes: an app the person installed, not an agentic function.
        // Its widgets are still walked for `agent-` names.
        let in_maya_row = {
            let mut cur = Some(w.clone());
            let mut found = false;
            while let Some(c) = cur {
                if c.widget_name() == "maya-update" {
                    found = true;
                    break;
                }
                cur = c.parent();
            }
            found
        };
        checked += 1;
        assert!(
            !w.widget_name().starts_with("agent-"),
            "{place}: agentic widget {} exists with AI off",
            w.widget_name()
        );
        if let Some(label) = w.downcast_ref::<gtk::Label>()
            && shown(&w)
        {
            let text = label.label().to_string();
            let lower = text.to_lowercase();
            let ai_word = text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word == "AI");
            // The AI tab's own button in the header stays: the tab is how
            // AI is turned on (AI-D2). So does the search's one result
            // for it.
            let in_switcher = w.ancestor(adw::ViewSwitcher::static_type()).is_some();
            if (text == "AI" && in_switcher)
                || (text == "AI & Agents" && within(&w, results))
                || in_maya_row
            {
                continue;
            }
            assert!(
                !lower.contains("assistant") && !ai_word,
                "{place}: \"{text}\" is shown with AI off"
            );
        }
    }
    assert!(checked > 50, "{place}: the walk found the window's widgets");
}

/// AI-D2: with AI off, the AI tab shows only the page's heading, the "Use
/// AI and agents" switch and its line. Every other group is hidden and no
/// `agent-` widget shows there.
#[gtk::test]
fn with_ai_off_the_ai_tab_shows_only_the_switch() {
    let (ui, _, _) = window_with_apps("ai-tab-off", "no-device\n");
    assert!(!ui.agents.enabled.is_active());
    crate::window::show_ai(&ui);
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("ai"));
    let page = &ui.agents;
    assert!(page.enabled.is_mapped());
    assert!(page.off_line.is_mapped());
    for (name, g) in [
        ("what they may do", &page.functions_group),
        ("web search", &page.web_group),
        ("the assistant", &page.assistant_group),
    ] {
        assert!(!g.is_mapped(), "{name} shows with AI off");
    }
    let mut widgets = Vec::new();
    all_widgets(&ui.ai.root, &mut widgets);
    let switch: &gtk::Widget = page.enabled.upcast_ref();
    let line: &gtk::Widget = page.off_line.upcast_ref();
    let mut shown = Vec::new();
    for w in &widgets {
        assert!(
            !(w.widget_name().starts_with("agent-") && w.is_mapped()),
            "{} shows",
            w.widget_name()
        );
        if let Some(l) = w.downcast_ref::<gtk::Label>()
            && l.is_mapped()
            && !l.label().is_empty()
            && !within(w, switch)
            && !within(w, line)
        {
            shown.push(l.label().to_string());
        }
    }
    // The heading: the group's title and its line.
    assert_eq!(
        shown,
        [
            "AI &amp; Agents",
            "Everything in Gimbal that uses AI is here, and nothing uses it until you turn it on."
        ]
    );
}

/// AI1: four tabs, the AI tab last, and no AI & Agents row in the Settings
/// sidebar.
#[gtk::test]
fn ai_is_a_tab_not_a_settings_page() {
    let (ui, _) = window("ai-tab", "no-device\n");
    let names: Vec<String> = (0..ui.tabs.pages().n_items())
        .filter_map(|i| ui.tabs.pages().item(i).and_downcast::<adw::ViewStackPage>())
        .map(|p| format!("{}:{}", p.name().unwrap(), p.title().unwrap()))
        .collect();
    assert_eq!(
        names,
        [
            "settings:Settings",
            "store:Store",
            "library:Library",
            "ai:AI"
        ]
    );
    let mut i = 0;
    while let Some(row) = ui.pages.row_at_index(i) {
        let mut widgets = Vec::new();
        all_widgets(row.upcast_ref(), &mut widgets);
        assert!(
            !widgets
                .iter()
                .filter_map(|w| w.downcast_ref::<gtk::Label>())
                .any(|l| l.label().contains("AI")),
            "a Settings row says AI"
        );
        i += 1;
    }
    assert!(
        ui.settings_pages
            .iter()
            .all(|(_, p)| p.tag().as_deref() != Some("agents"))
    );
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("settings"));
    assert_eq!(
        ui.pages.selected_row().as_ref(),
        Some(&ui.settings_pages[0].0)
    );
}

/// AI1: searching for the assistant finds AI & Agents once; picking it
/// opens the AI tab, with the switch there.
#[gtk::test]
fn searching_for_the_assistant_opens_the_ai_tab() {
    let (ui, _, _) = window_with_apps("search-ai", "no-device\n");
    for text in ["assistant", "agents", "claude"] {
        search_for(&ui, text);
        assert_eq!(result_titles(&ui), ["AI & Agents"], "{text}");
    }
    // Its icon is the AI tab's.
    let row = ui.results.row_at_index(0).unwrap();
    let mut widgets = Vec::new();
    all_widgets(row.upcast_ref(), &mut widgets);
    let icon = widgets
        .iter()
        .find_map(|w| w.downcast_ref::<gtk::Image>())
        .and_then(gtk::Image::icon_name);
    assert_eq!(icon.as_deref(), Some(crate::ai_tab::ICON));
    // Enter opens it.
    ui.search.emit_activate();
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("ai"));
    assert!(ui.agents.enabled.is_mapped());
    // A click does too.
    ui.tabs.set_visible_child_name("settings");
    search_for(&ui, "assistant");
    ui.results.row_at_index(0).unwrap().emit_activate();
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("ai"));
}

/// AI1: `--ai` opens the AI tab in a fresh start, and `app.ai` in a Gimbal
/// Manager that's already open.
#[gtk::test]
fn the_ai_flag_and_action_open_the_ai_tab() {
    let (ui, _, _) = window_with_apps("ai-flag", "no-device\n");
    let app = ui.app.clone();
    crate::activate(&app, &ui, &["--ai".to_string()]);
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("ai"));
    ui.tabs.set_visible_child_name("store");
    let u = ui.clone();
    crate::add_ai_action(&app, move |_| u.clone());
    app.activate_action("ai", None);
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("ai"));
    assert!(ui.window.is_visible());
}

/// AI1: turning AI on in the welcome ends on the AI tab with the switch on.
#[gtk::test]
fn the_welcome_turning_ai_on_ends_on_the_ai_tab() {
    let (ui, _, _) = window_with_apps_then("welcome-ai-on", "no-device\n", |_| {});
    assert!(!ui.agents.enabled.is_active());
    let w = welcome_for(&ui);
    w.walking.set(true);
    w.ai.set_active(true);
    crate::welcome::open_part(&w, "done");
    wl_button(&w, "wl-finish").emit_clicked();
    spin();
    assert!(ui.agents.enabled.is_active());
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("ai"));
    assert!(ui.window.is_visible());
}

#[gtk::test]
fn with_ai_off_nothing_agentic_exists_anywhere() {
    let (ui, _, _) = window_with_apps_then("vanilla", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    for tab in ["settings", "store", "library"] {
        ui.tabs.set_visible_child_name(tab);
        assert_vanilla(&ui, tab);
    }
    // AI2: no Local AI scan ran (no engine store read, no engine asked).
    assert_eq!(ui.ai.local.scans.get(), 0);
    // An imported .deb Gimbal doesn't know: no "Ask the assistant".
    ui.tabs.set_visible_child_name("library");
    let ap = open_installed(&ui, "Mystery");
    assert_eq!(
        ap.model
            .borrow()
            .as_ref()
            .unwrap()
            .row(gm_core::page::Kind::Deb)
            .unwrap()
            .deb_check,
        gm_core::page::DebCheck::Unknown
    );
    assert_vanilla(&ui, "the app page");
    find_button(ap.kinds.upcast_ref(), "set-deb-source")
        .unwrap()
        .emit_clicked();
    let form = source_form(&ui);
    assert_vanilla(&ui, "the source dialog");
    form.dialog.force_close();
}

#[gtk::test]
fn a_function_turned_off_loses_only_its_button() {
    let (ui, _, dir) = window_with_apps_then("agents-one-off", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
        std::fs::write(
            dir.join("agents.json"),
            r#"{"enabled":true,"functions":{"update-sources":false},"provider":"compatible","endpoint":"http://127.0.0.1:11434/v1"}"#,
        )
        .unwrap();
    });
    let row = |id: &str| {
        ui.agents
            .functions
            .iter()
            .find(|(f, _)| *f == id)
            .map(|(_, r)| r.clone())
            .unwrap()
    };
    assert!(!row("update-sources").is_active());
    assert!(row("install-scripts").is_active());
    settle("the index", || ui.apps.search.index.borrow().is_some());
    let ap = open_installed(&ui, "Mystery");
    assert!(find_button(ap.kinds.upcast_ref(), "agent-ask-deb-source").is_none());
    assert!(find_button(ap.kinds.upcast_ref(), "set-deb-source").is_some());
    assert!(ui.apps.source.agent_allowed("install-scripts").is_some());

    // On again: the button is back on the page.
    row("update-sources").set_active(true);
    assert!(saved_agents(&dir).function_on("update-sources"));
    crate::app_page::redraw(&ui.apps);
    assert!(find_button(ap.kinds.upcast_ref(), "agent-ask-deb-source").is_some());
}

#[gtk::test]
fn turning_ai_on_turns_every_function_on() {
    let (ui, _, dir) = window_with_apps_then("agents-on", "no-device\n", |dir| {
        std::fs::write(
            dir.join("agents.json"),
            r#"{"enabled":false,"functions":{"install-scripts":false},"web":"never"}"#,
        )
        .unwrap();
    });
    let page = ui.agents.clone();
    assert!(!page.functions[0].1.is_active(), "kept while off");
    page.enabled.set_active(true);
    assert!(page.functions.iter().all(|(_, r)| r.is_active()));
    let saved = saved_agents(&dir);
    assert!(saved.enabled && saved.functions.is_empty());
    assert_eq!(saved.web, gm_core::agents::Web::Never, "web kept");
    // Off keeps every choice (AG8).
    page.functions[1].1.set_active(false);
    page.enabled.set_active(false);
    let saved = saved_agents(&dir);
    assert!(!saved.enabled && !saved.function_on("update-sources"));
}

#[gtk::test]
fn the_older_assistant_file_moves_to_agents_json() {
    let (ui, _, dir) = window_with_apps_then("agents-move", "no-device\n", |dir| {
        std::fs::write(
            dir.join("assistant.json"),
            r#"{"enabled":true,"provider":"claude-code","model":"","web":true}"#,
        )
        .unwrap();
    });
    assert!(ui.agents.enabled.is_active());
    assert!(ui.agents.functions.iter().all(|(_, r)| r.is_active()));
    assert_eq!(ui.agents.web.selected(), 2, "Always");
    assert!(dir.join("agents.json").is_file());
    assert!(dir.join("assistant.json.old").is_file() && !dir.join("assistant.json").exists());
}

#[gtk::test]
fn web_search_never_asks_nothing() {
    let (ui, _, _) = window_with_apps_then("agents-web-never", "no-device\n", |dir| {
        std::fs::write(
            dir.join("agents.json"),
            r#"{"enabled":true,"provider":"claude-code","web":"never"}"#,
        )
        .unwrap();
    });
    assert!(ui.agents.web.is_sensitive(), "Claude Code can search");
    let got: Rc<std::cell::Cell<Option<bool>>> = Rc::default();
    let g = got.clone();
    crate::app_page::web_question(&ui.apps, "Mystery", move |web| g.set(Some(web)));
    assert!(ui.apps.web_dialog.borrow().is_none(), "never asked");
    assert_eq!(got.get(), Some(false));
    // A provider that can't search: the row says so and can't be changed.
    ui.agents.provider.set_selected(
        gm_core::assistant::Provider::ALL
            .iter()
            .position(|p| *p == gm_core::assistant::Provider::Anthropic)
            .unwrap() as u32,
    );
    assert!(!ui.agents.web.is_sensitive());
    assert!(
        ui.agents
            .web
            .subtitle()
            .unwrap()
            .contains("can't search the web")
    );
}

// ---- AppImages (P5a) -----------------------------------------------------

/// An AppImage: gm-core's fake ELF runtime and a real SquashFS image
/// (mksquashfs) with a desktop file and metainfo.
fn appimage(dir: &std::path::Path, id: &str, name: &str, version: &str, kind: u8) -> PathBuf {
    let app = dir.join(format!("appdir-{id}-{version}-{kind}"));
    std::fs::create_dir_all(app.join("usr/share/applications")).unwrap();
    std::fs::create_dir_all(app.join("usr/share/metainfo")).unwrap();
    std::fs::write(
        app.join(format!("usr/share/applications/{id}.desktop")),
        format!("[Desktop Entry]\nName={name}\nComment=Does things\nExec=tool %U\n"),
    )
    .unwrap();
    std::fs::write(
        app.join(format!("usr/share/metainfo/{id}.metainfo.xml")),
        format!("<component><developer><name>Example Inc</name></developer><releases><release version=\"{version}\"/></releases></component>"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        format!("usr/share/applications/{id}.desktop"),
        app.join(format!("{id}.desktop")),
    )
    .unwrap();
    let image = dir.join(format!("{id}-{version}-{kind}.sqfs"));
    let ok = std::process::Command::new("mksquashfs")
        .arg(&app)
        .arg(&image)
        .args(["-quiet", "-all-root", "-noappend"])
        .stdout(std::process::Stdio::null())
        .status()
        .expect("mksquashfs (squashfs-tools)")
        .success();
    assert!(ok);
    let (mut bytes, _) = gm_core::appimage::testing::fake_runtime(kind, &[], &[]);
    bytes.extend(std::fs::read(&image).unwrap());
    let out = dir.join(format!("{name}-{version}-{kind}-x86_64.AppImage").replace(' ', "_"));
    std::fs::write(&out, bytes).unwrap();
    out
}

fn appimage_preview(ui: &Ui, path: &std::path::Path) -> Rc<crate::apps_page::AppImageForm> {
    crate::apps_page::open_file(&ui.apps, path);
    settle("the AppImage preview", || {
        ui.apps.appimage_preview.borrow().is_some()
    });
    ui.apps.appimage_preview.borrow().clone().unwrap()
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[gtk::test]
fn an_appimage_runs_once_without_installing_anything() {
    let (ui, _, dir) = window_with_apps("appimage-run", "no-device\n");
    let file = appimage(&dir, "org.example.Tool", "Example Tool", "2.4.1", 2);
    let form = appimage_preview(&ui, &file);
    assert_eq!(form.dialog.heading().unwrap(), "Run or add “Example Tool”?");
    assert_eq!(form.dialog.default_response().unwrap(), "run");
    // M50: Add waits for the check; Run once doesn't.
    assert!(!form.dialog.is_response_enabled("add"));
    assert!(form.dialog.is_response_enabled("run"));
    settle("the screener's check", || form.screen.borrow().is_some());
    assert!(form.dialog.is_response_enabled("add"));
    assert_eq!(form.preview.meta.publisher, "Example Inc");
    assert!(form.nix.is_none());
    form.dialog.emit_by_name::<()>("response", &[&"run"]);
    assert_eq!(read(dir.join("ran.log")).trim(), file.to_string_lossy());
    assert_eq!(ui.apps.note.label(), "Starting Example Tool…");
    assert!(!dir.join("apps.json").exists(), "nothing installed");
    assert!(ui.apps.appimage_preview.borrow().is_none());
}

#[gtk::test]
fn add_to_apps_installs_then_starts_the_installed_app() {
    let (ui, _, dir) = window_with_apps("appimage-add", "no-device\n");
    let file = appimage(&dir, "org.example.Tool", "Example Tool", "2.4.1", 2);
    let form = appimage_preview(&ui, &file);
    form.dialog.emit_by_name::<()>("response", &[&"add"]);
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(app_titles(&ui), ["Example Tool"]);
    assert_eq!(
        rows(&ui.apps.list)[0].subtitle().unwrap(),
        "AppImage · version 2.4.1 · from Example Inc"
    );
    settle("the app to start", || {
        !read(dir.join("launched.log")).is_empty()
    });
    assert_eq!(read(dir.join("launched.log")).trim(), "org.example.Tool");
    assert!(
        read(dir.join("ran.log")).is_empty(),
        "the download isn't run"
    );
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Example Tool is installed and starting. Next time, find it in your apps."
    );
    // Remove takes it off the list.
    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Remove("org.example.Tool".into()),
    );
    assert!(finish(&ui).ok);
    assert!(app_titles(&ui).is_empty());
}

#[gtk::test]
fn a_failed_add_starts_nothing() {
    let (ui, _, dir) = window_with_apps("appimage-broken", "no-device\n");
    let file = appimage(&dir, "broken", "Broken", "1.0", 2);
    let form = appimage_preview(&ui, &file);
    form.dialog.emit_by_name::<()>("response", &[&"add"]);
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    for _ in 0..50 {
        glib::MainContext::default().iteration(false);
    }
    assert!(read(dir.join("launched.log")).is_empty());
    assert!(app_titles(&ui).is_empty());
}

#[gtk::test]
fn an_appimage_with_a_nixos_version_offers_it_first() {
    let (ui, _, dir) = window_with_apps("appimage-nix", "no-device\n");
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1,"appimages":{"org.example.Tool":{"attr":"example-tool","name":"Example Tool","version":"2.3.0"}}}"#,
    )
    .unwrap();
    let file = appimage(&dir, "org.example.Tool", "Example Tool", "2.4.1", 2);
    let form = appimage_preview(&ui, &file);
    assert_eq!(
        form.dialog.heading().unwrap(),
        "“Example Tool” is also available from NixOS"
    );
    assert!(form.use_nix.as_ref().unwrap().is_active());
    form.dialog.emit_by_name::<()>("response", &[&"add"]);
    assert!(finish(&ui).ok);
    let apps = gm_system::installed(&dir).unwrap();
    assert_eq!(
        apps.nix("example-tool").unwrap().instead_of,
        "org.example.Tool"
    );
    assert!(apps.appimages.is_empty());
}

#[gtk::test]
fn an_appimage_gimbal_cant_install_can_still_run_once() {
    let (ui, _, dir) = window_with_apps("appimage-type1", "no-device\n");
    let file = appimage(&dir, "org.example.Old", "Old App", "1.0", 1);
    let form = appimage_preview(&ui, &file);
    assert_eq!(
        form.preview.problem.as_deref(),
        Some(gm_core::appimage::UNSUPPORTED)
    );
    assert!(!form.dialog.is_response_enabled("add"));
    assert!(form.dialog.is_response_enabled("run"));
    form.dialog.emit_by_name::<()>("response", &[&"run"]);
    assert_eq!(read(dir.join("ran.log")).trim(), file.to_string_lossy());
}

#[gtk::test]
fn an_appimage_update_is_offered_and_installed() {
    let (ui, _, dir) = window_with_apps("appimage-update", "no-device\n");
    let file = appimage(&dir, "org.example.Tool", "Example Tool", "2.4.1", 2);
    appimage_preview(&ui, &file)
        .dialog
        .emit_by_name::<()>("response", &[&"add"]);
    assert!(finish(&ui).ok);
    settle("the first check", || !ui.apps.checking.get());
    assert!(ui.apps.check_updates.is_visible());

    // Nothing newer yet.
    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "Your apps are up to date."
    });
    assert!(find_button(ui.apps.list.upcast_ref(), "update-org.example.Tool").is_none());

    std::fs::write(
        dir.join("updates.json"),
        r#"{"org.example.Tool":{"version":"2.5.0","url":"https://example.com/Tool-2.5.0-x86_64.AppImage","file_name":"Tool-2.5.0-x86_64.AppImage"}}"#,
    )
    .unwrap();
    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "An update is available."
    });
    assert_eq!(
        rows(&ui.apps.list)[0].subtitle().unwrap(),
        "AppImage · version 2.4.1 · from Example Inc · Update available: version 2.5.0"
    );
    let update = find_button(ui.apps.list.upcast_ref(), "update-org.example.Tool").unwrap();
    update.emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    settle("the redraw", || {
        rows(&ui.apps.list)[0].subtitle().unwrap() == "AppImage · version 2.5.0 · from Example Inc"
    });
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Example Tool is updated to version 2.5.0."
    );
}

// ---- The Library tab (P5e) -----------------------------------------------

/// The Library tab's badge number.
fn badge(ui: &Ui) -> u32 {
    ui.apps
        .library_tab
        .borrow()
        .as_ref()
        .unwrap()
        .badge_number()
}

#[gtk::test]
fn the_library_lists_updates_first_and_updates_all() {
    let (ui, _, dir) = window_with_apps("library-update-all", "no-device\n");
    // The list and its buttons are in the Library tab; the Store points there.
    assert!(ui.apps.list.is_ancestor(&ui.apps.library_root));
    assert!(ui.apps.check_updates.is_ancestor(&ui.apps.library_root));
    assert!(!ui.apps.list.is_ancestor(&ui.apps.root));
    assert!(ui.apps.install.is_ancestor(&ui.apps.root));
    assert!(ui.apps.pointer.is_visible());
    assert_eq!(
        ui.apps.pointer.label(),
        "Your installed apps and updates are in Library."
    );
    for (id, name) in [
        ("org.example.Another", "Another App"),
        ("org.example.Tool", "Example Tool"),
        ("org.example.Zed", "Zed Tool"),
    ] {
        let file = appimage(&dir, id, name, "1.0", 2);
        appimage_preview(&ui, &file)
            .dialog
            .emit_by_name::<()>("response", &[&"add"]);
        assert!(finish(&ui).ok);
    }
    settle("the first check", || !ui.apps.checking.get());
    assert_eq!(app_titles(&ui), ["Another App", "Example Tool", "Zed Tool"]);
    assert_eq!(badge(&ui), 0);
    assert!(!ui.apps.update_all.is_visible());

    // One update: its app comes first, and the tab's badge says 1.
    std::fs::write(
        dir.join("updates.json"),
        r#"{"org.example.Zed":{"version":"2.0","url":"https://example.com/Zed-2.0-x86_64.AppImage","file_name":"Zed-2.0-x86_64.AppImage"}}"#,
    )
    .unwrap();
    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "An update is available."
    });
    assert_eq!(app_titles(&ui), ["Zed Tool", "Another App", "Example Tool"]);
    assert_eq!(badge(&ui), 1);
    assert!(!ui.apps.update_all.is_visible(), "shown from two updates");

    // Two: "Update all" updates both, one after the other.
    std::fs::write(
        dir.join("updates.json"),
        r#"{"org.example.Zed":{"version":"2.0","url":"https://example.com/Zed-2.0-x86_64.AppImage","file_name":"Zed-2.0-x86_64.AppImage"},
            "org.example.Another":{"version":"1.5","url":"https://example.com/Another-1.5-x86_64.AppImage","file_name":"Another-1.5-x86_64.AppImage"}}"#,
    )
    .unwrap();
    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "2 updates are available."
    });
    assert_eq!(app_titles(&ui), ["Another App", "Zed Tool", "Example Tool"]);
    assert_eq!(badge(&ui), 2);
    assert!(ui.apps.update_all.is_visible());
    ui.apps.update_all.emit_clicked();
    settle("both updates", || {
        *ui.apps.last_toast.borrow() == "Your apps are updated."
    });
    let apps = gm_system::installed(&dir).unwrap();
    assert_eq!(apps.appimage("org.example.Zed").unwrap().version, "2.0");
    assert_eq!(apps.appimage("org.example.Another").unwrap().version, "1.5");

    // A row opens its page in the Library's own pages.
    rows(&ui.apps.list)[0].emit_activate();
    let ap = page_open(&ui);
    assert!(ap.nav == ui.apps.library_nav);
    assert_eq!(
        ui.apps.nav.visible_page().and_then(|p| p.tag()).as_deref(),
        Some("store"),
        "the Store stays where it was"
    );
    back(&ui);
}

const OLD_REV: &str = "aaaaaaa1111111111111111111111111111111111";
const NEW_REV: &str = "bbbbbbb2222222222222222222222222222222222";

/// An installed system's `flake.lock` at `rev`, following `stable`.
fn lock_at(rev: &str) -> String {
    format!(
        r#"{{"nodes":{{"root":{{"inputs":{{"gimbal":"gimbal"}}}},
  "gimbal":{{"inputs":{{"nixpkgs":"nixpkgs"}},
    "locked":{{"type":"github","owner":"Kcanady21","repo":"gimbal-nix","rev":"{rev}","lastModified":1764892800}},
    "original":{{"type":"github","owner":"Kcanady21","repo":"gimbal-nix","ref":"stable"}}}},
  "nixpkgs":{{"locked":{{"rev":"nixpkgs-rev","narHash":"sha256-x"}}}}}},
 "root":"root","version":7}}"#
    )
}

fn system_fixture(dir: &std::path::Path, remote: &str) {
    std::fs::write(dir.join("flake.lock"), lock_at(OLD_REV)).unwrap();
    std::fs::write(dir.join("remote-rev"), remote).unwrap();
}

/// Waits for the newest version's answer, then returns the group's lines.
fn system_lines(ui: &Ui) -> (String, String) {
    settle("the newest version", || {
        ui.apps.system.state.borrow().latest != crate::library_page::Latest::Checking
    });
    (
        ui.apps.system.version.title().to_string(),
        ui.apps
            .system
            .version
            .subtitle()
            .unwrap_or_default()
            .to_string(),
    )
}

#[gtk::test]
fn the_library_shows_gimbal_os_up_to_date() {
    let (ui, _, _) = window_with_apps_then("library-latest", "no-device\n", |dir| {
        system_fixture(dir, OLD_REV);
    });
    let (title, subtitle) = system_lines(&ui);
    assert!(title.starts_with("Gimbal OS aaaaaaa ("), "{title}");
    assert_eq!(subtitle, "This is the latest version.");
    assert!(!ui.apps.system.update.is_visible());
    assert!(!ui.apps.system.prepared.is_visible());
    assert!(!ui.apps.system.kernel.is_visible());
    assert_eq!(badge(&ui), 0);
    // "Apply my changes" is always there, under Advanced.
    ui.apps.system.apply.emit_clicked();
    assert!(finish(&ui).ok);
    assert_eq!(*ui.apps.last_toast.borrow(), "Your changes are applied.");
}

#[gtk::test]
fn the_library_offers_a_newer_gimbal_os_and_updates() {
    let (ui, _, dir) = window_with_apps_then("library-newer", "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
    });
    let (_, subtitle) = system_lines(&ui);
    assert_eq!(subtitle, "A newer version is available: bbbbbbb.");
    assert!(ui.apps.system.update.is_visible());
    assert_eq!(
        ui.apps.system.prepared.title(),
        "It will be downloaded and built during the update. That can take a while; the computer stays usable."
    );
    assert_eq!(badge(&ui), 1);

    // Prepared overnight.
    std::fs::create_dir_all(dir.join("prepared")).unwrap();
    let now = glib::DateTime::now_local().unwrap().to_unix();
    std::fs::write(
        dir.join("prepared/state.json"),
        format!(r#"{{"rev":"{NEW_REV}","time":{},"ok":true,"message":"Gimbal OS bbbbbbb is prepared."}}"#, now - 4 * 3600),
    )
    .unwrap();
    crate::library_page::refresh(&ui.apps);
    system_lines(&ui);
    assert_eq!(
        ui.apps.system.prepared.title(),
        "Ready to install: prepared last night."
    );
    assert!(!ui.apps.system.failed.is_visible());

    ui.apps.system.update.emit_clicked();
    answer_update(&ui, false, "update");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Gimbal OS is updated from aaaaaaa to bbbbbbb."
    );
    assert!(!ui.apps.note.is_visible(), "not a note in the apps list");
    let (title, subtitle) = system_lines(&ui);
    assert!(title.starts_with("Gimbal OS bbbbbbb"), "{title}");
    assert_eq!(subtitle, "This is the latest version.");
    assert!(!ui.apps.system.update.is_visible());
    assert_eq!(badge(&ui), 0);
}

#[gtk::test]
fn a_prepare_that_found_a_failed_import_says_so() {
    let (ui, _, dir) = window_with_apps_then("library-failed", "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
    });
    let file = appimage(&dir, "zoom", "Zoom Workplace", "6.0", 2);
    appimage_preview(&ui, &file)
        .dialog
        .emit_by_name::<()>("response", &[&"add"]);
    assert!(finish(&ui).ok);
    std::fs::create_dir_all(dir.join("prepared")).unwrap();
    std::fs::write(
        dir.join("prepared/state.json"),
        format!(r#"{{"rev":"{NEW_REV}","time":1,"ok":false,"failed":["zoom-6.0"],"message":"error: builder for '/nix/store/x-zoom-6.0.drv' failed with exit code 1"}}"#),
    )
    .unwrap();
    crate::library_page::refresh(&ui.apps);
    system_lines(&ui);
    assert!(ui.apps.system.failed.is_visible());
    assert_eq!(
        ui.apps.system.failed.title(),
        "Zoom Workplace doesn't build with this update yet. Updating anyway will try it in compatibility mode."
    );
    assert!(ui.apps.system.failed_log.label().contains("zoom-6.0.drv"));
    assert_eq!(
        ui.apps.system.prepared.title(),
        "It will be downloaded and built during the update. That can take a while; the computer stays usable.",
        "a failed prepare isn't ready"
    );
}

/// HANDOFF-24 T1 + r1 F1/F4/F5: the publishing job's row, in plain words for
/// every state of its status file — a result written by this run shown at
/// once while it runs, the held line under a published rev, the click's first
/// seconds covered — and never "nixpkgs", "unstable" or "revision".
#[test]
fn os_job_words_say_what_the_check_is_doing_in_plain_words() {
    use crate::library_page::{OsJobClick, OsJobHeld, OsJobRow, OsJobStatus, os_job_words};
    let now = 2_000_000_000;
    let st = |state: &str| OsJobStatus {
        state: state.into(),
        at: now,
        ..Default::default()
    };
    let row = |title: &str| {
        Some(OsJobRow {
            title: title.to_string(),
            subtitle: None,
        })
    };
    // No job installed: nothing to say, whatever the file holds.
    assert_eq!(os_job_words(None, false, false, None, now, None), None);
    assert_eq!(
        os_job_words(Some(&st("published")), false, false, None, now, None),
        None
    );
    // Running: checking, with or without a status file yet.
    assert_eq!(
        os_job_words(None, true, true, None, now, None),
        row("Checking NixOS for new versions…")
    );
    assert_eq!(
        os_job_words(Some(&st("nothing-new")), true, true, None, now, None),
        row("Checking NixOS for new versions…"),
        "an old result doesn't matter while it runs"
    );
    // HANDOFF-24 r1 F1: the job writes its result before the report's last
    // steps; a result written by this run (at the click's time or later) is
    // the row's answer even while the unit still runs.
    let click = OsJobClick {
        at: now - 10,
        unit_seen: true,
    };
    assert_eq!(
        os_job_words(
            Some(&st("nothing-new")),
            true,
            true,
            None,
            now,
            Some(&click)
        ),
        row("Nothing new")
    );
    let mut published_running = st("published");
    published_running.rev = "ccccccc".into();
    assert_eq!(
        os_job_words(
            Some(&published_running),
            true,
            true,
            Some("ddddddd1111"),
            now,
            Some(&click)
        ),
        Some(OsJobRow {
            title: "Published: Gimbal OS ccccccc.".into(),
            subtitle: None,
        })
    );
    // HANDOFF-24 r1 F4: published and held together — the rev, and the held
    // line under it. Same for committed.
    let mut held = st("published");
    held.rev = "ggggggg".into();
    held.held = vec![OsJobHeld {
        what: "Noctalia 5.7.0 and the login screen 1.7.2".into(),
        why: "rolling-noctalia: x".into(),
    }];
    assert_eq!(
        os_job_words(Some(&held), false, true, Some("ddddddd1111"), now, None),
        Some(OsJobRow {
            title: "Published: Gimbal OS ggggggg.".into(),
            subtitle: Some(
                "Noctalia 5.7.0 and the login screen 1.7.2 didn't pass Gimbal's checks, so it's held back."
                    .into()
            ),
        })
    );
    let mut committed_held = st("committed");
    committed_held.rev = "eeeeeee".into();
    committed_held.held = vec![OsJobHeld {
        what: "Tailscale 1.106.4".into(),
        why: "rolling-tailscale: x".into(),
    }];
    assert_eq!(
        os_job_words(
            Some(&committed_held),
            false,
            true,
            Some("fffffff"),
            now,
            None
        ),
        Some(OsJobRow {
            title: "A new version is ready but not published yet: Gimbal OS eeeeeee.".into(),
            subtitle: Some(
                "Tailscale 1.106.4 didn't pass Gimbal's checks, so it's held back.".into()
            ),
        })
    );
    // A held-only run (nothing else moved): the held line is the news.
    let mut held_only = st("nothing-new");
    held_only.held = held.held.clone();
    assert_eq!(
        os_job_words(Some(&held_only), false, true, None, now, None),
        row(
            "Noctalia 5.7.0 and the login screen 1.7.2 didn't pass Gimbal's checks, so it's held back."
        )
    );
    // Testing: what's being tested.
    let mut testing = st("testing");
    testing.testing = [
        "Noctalia 5.7.0".to_string(),
        "the login screen 1.7.2".to_string(),
    ]
    .to_vec();
    assert_eq!(
        os_job_words(Some(&testing), false, true, None, now, None),
        row("Testing new versions: Noctalia 5.7.0 and the login screen 1.7.2.")
    );
    // Nothing new.
    assert_eq!(
        os_job_words(Some(&st("nothing-new")), false, true, None, now, None),
        row("Nothing new")
    );
    // Published, and the update already installed.
    let mut published = st("published");
    published.rev = "ccccccc".into();
    assert_eq!(
        os_job_words(
            Some(&published),
            false,
            true,
            Some("ddddddd1111"),
            now,
            None
        ),
        row("Published: Gimbal OS ccccccc.")
    );
    assert_eq!(
        os_job_words(
            Some(&published),
            false,
            true,
            Some("ccccccc2222"),
            now,
            None
        ),
        None,
        "installed: the row's own words say it's the latest"
    );
    // Committed but not published (a --no-push run).
    let mut committed = st("committed");
    committed.rev = "eeeeeee".into();
    assert_eq!(
        os_job_words(Some(&committed), false, true, Some("fffffff"), now, None),
        row("A new version is ready but not published yet: Gimbal OS eeeeeee.")
    );
    // A run that stopped: why.
    let mut failed = st("failed");
    failed.why = "Kyle's system didn't build: x".into();
    assert_eq!(
        os_job_words(Some(&failed), false, true, None, now, None),
        row("The update check couldn't finish. Kyle's system didn't build: x")
    );
    // A job that stopped without finishing goes quiet after two minutes.
    assert_eq!(
        os_job_words(Some(&st("checking")), false, true, None, now + 121, None),
        None
    );
    // A result older than two weekly runs is not this computer's news.
    assert_eq!(
        os_job_words(
            Some(&OsJobStatus {
                state: "nothing-new".into(),
                at: now - 15 * 24 * 3600,
                ..Default::default()
            }),
            false,
            true,
            None,
            now,
            None
        ),
        None
    );
    // Plain words only.
    let words = os_job_words(
        Some(&{
            let mut s = st("published");
            s.rev = "ccccccc".into();
            s.held = vec![OsJobHeld {
                what: "Noctalia 5.7.0".into(),
                why: "".into(),
            }];
            s
        }),
        false,
        true,
        None,
        now,
        None,
    )
    .unwrap();
    let subtitle = words.subtitle.clone().unwrap_or_default();
    for jargon in ["nixpkgs", "unstable", "revision"] {
        for text in [&words.title, &subtitle] {
            assert!(!text.contains(jargon), "{jargon} in \"{text}\"");
        }
    }
}

/// HANDOFF-24 r1 F5: the first seconds after a click. The unit can take a
/// moment to appear, and the status file still holds the previous run's
/// result: the row keeps saying the check is running until a status from
/// this run or the unit itself shows up (up to 30 seconds), and says so if
/// the unit never starts.
#[test]
fn os_job_words_cover_the_first_seconds_after_a_click() {
    use crate::library_page::{OsJobClick, OsJobRow, OsJobStatus, os_job_words};
    let now = 2_000_000_000;
    // The previous run's result, written before the click.
    let stale = OsJobStatus {
        state: "nothing-new".into(),
        at: now - 3600,
        ..Default::default()
    };
    let click = OsJobClick {
        at: now,
        unit_seen: false,
    };
    // The stale status at the first poll: still checking, not the old result.
    assert_eq!(
        os_job_words(Some(&stale), false, true, None, now, Some(&click)),
        Some(OsJobRow {
            title: "Checking NixOS for new versions…".into(),
            subtitle: None,
        })
    );
    // A status from this run (written at or after the click) is the answer.
    let fresh = OsJobStatus {
        state: "testing".into(),
        at: now + 1,
        testing: ["Noctalia 5.7.0".to_string()].to_vec(),
        ..Default::default()
    };
    assert_eq!(
        os_job_words(Some(&fresh), false, true, None, now + 2, Some(&click)),
        Some(OsJobRow {
            title: "Testing new versions: Noctalia 5.7.0.".into(),
            subtitle: None,
        })
    );
    // The unit seen running: the row follows the status file again.
    let seen = OsJobClick {
        unit_seen: true,
        ..click
    };
    assert_eq!(
        os_job_words(Some(&stale), false, true, None, now + 2, Some(&seen)),
        Some(OsJobRow {
            title: "Nothing new".into(),
            subtitle: None,
        })
    );
    // The unit never started: after 30 seconds, the row says so.
    assert_eq!(
        os_job_words(Some(&stale), false, true, None, now + 29, Some(&click)),
        Some(OsJobRow {
            title: "Checking NixOS for new versions…".into(),
            subtitle: None,
        })
    );
    assert_eq!(
        os_job_words(Some(&stale), false, true, None, now + 30, Some(&click)),
        Some(OsJobRow {
            title: "Couldn't start the update check.".into(),
            subtitle: None,
        })
    );
    // No status file at all: the same first seconds, then the same words.
    assert_eq!(
        os_job_words(None, false, true, None, now + 5, Some(&click)),
        Some(OsJobRow {
            title: "Checking NixOS for new versions…".into(),
            subtitle: None,
        })
    );
    assert_eq!(
        os_job_words(None, false, true, None, now + 31, Some(&click)),
        Some(OsJobRow {
            title: "Couldn't start the update check.".into(),
            subtitle: None,
        })
    );
}

/// HANDOFF-24 T1: Check for updates starts the publishing job when it's
/// installed (asked for the unit; the tests' stand-in keeps a marker), and
/// the row says the check is running.
#[gtk::test]
fn check_for_updates_starts_the_publishing_job_when_installed() {
    let (ui, _, dir) = window_with_apps_then("os-job-click", "no-device\n", |dir| {
        system_fixture(dir, OLD_REV);
        std::fs::write(dir.join("os-weekly-installed"), "").unwrap();
    });
    system_lines(&ui);
    assert!(
        !ui.apps.system.job.is_visible(),
        "nothing said before a click"
    );
    ui.apps.check_updates.emit_clicked();
    let starts = std::fs::read_to_string(dir.join("os-weekly-starts.log")).unwrap();
    assert_eq!(starts.trim(), "gimbal-os-weekly.service");
    assert!(ui.apps.system.job.is_visible());
    assert_eq!(
        ui.apps.system.job.title(),
        "Checking NixOS for new versions…"
    );
}

/// HANDOFF-24 r1 F5: the status file still holds the previous run's result
/// when the click's first polls land — the unit hasn't appeared yet. The row
/// keeps saying the check is running instead of the old result.
#[gtk::test]
fn the_row_keeps_checking_while_the_clicks_unit_has_not_appeared() {
    let (ui, _, dir) = window_with_apps_then("os-job-first-poll", "no-device\n", |dir| {
        system_fixture(dir, OLD_REV);
        std::fs::write(dir.join("os-weekly-installed"), "").unwrap();
        std::fs::create_dir_all(dir.join("os-weekly")).unwrap();
    });
    system_lines(&ui);
    let s = &ui.apps.system;
    // The previous run's result, written an hour before the click.
    let stale = format!(
        r#"{{"state":"nothing-new","at":{}}}"#,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 3600
    );
    std::fs::write(dir.join("os-weekly").join("status.json"), &stale).unwrap();
    ui.apps.check_updates.emit_clicked();
    assert_eq!(s.job.title(), "Checking NixOS for new versions…");
    // The first poll reads the old file (coming back to the tab does too):
    // the row still says the check is running, not the old result.
    crate::library_page::refresh(&ui.apps);
    assert_eq!(s.job.title(), "Checking NixOS for new versions…");
    assert!(s.job.is_visible());
}

/// HANDOFF-24 T1: on a computer without the job, the click checks what's
/// published, as before — no start, no row.
#[gtk::test]
fn without_the_job_the_click_only_checks_what_is_published() {
    let (ui, _, dir) = window_with_apps_then("os-job-nojob", "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
    });
    system_lines(&ui);
    ui.apps.check_updates.emit_clicked();
    assert!(!dir.join("os-weekly-starts.log").exists());
    assert!(!ui.apps.system.job.is_visible());
    assert_eq!(
        ui.apps.system.version.subtitle().unwrap_or_default(),
        "A newer version is available: bbbbbbb."
    );
}

/// HANDOFF-24 T1: the row shows the job's result from its status file:
/// nothing new, testing, published, held back, stopped.
#[gtk::test]
fn the_library_row_shows_the_publishing_jobs_result() {
    let (ui, _, dir) = window_with_apps_then("os-job-result", "no-device\n", |dir| {
        system_fixture(dir, OLD_REV);
        std::fs::write(dir.join("os-weekly-installed"), "").unwrap();
        std::fs::create_dir_all(dir.join("os-weekly")).unwrap();
    });
    system_lines(&ui);
    let s = &ui.apps.system;
    let status = dir.join("os-weekly").join("status.json");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let show = |json: String| {
        std::fs::write(&status, &json).unwrap();
        crate::library_page::refresh(&ui.apps);
        assert!(s.job.is_visible(), "{json}");
        (
            s.job.title().to_string(),
            // The row always sets its subtitle (an empty one clears a stale
            // line); an empty subtitle is no subtitle.
            s.job
                .subtitle()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
        )
    };
    assert_eq!(
        show(r#"{"state":"nothing-new","at":NOW}"#.replace("NOW", &now.to_string())),
        ("Nothing new".to_string(), None)
    );
    assert_eq!(
        show(
            r#"{"state":"testing","at":NOW,"testing":["Noctalia 5.7.0","the login screen 1.7.2"]}"#
                .replace("NOW", &now.to_string())
        ),
        (
            "Testing new versions: Noctalia 5.7.0 and the login screen 1.7.2.".to_string(),
            None
        )
    );
    assert_eq!(
        show(r#"{"state":"published","at":NOW,"rev":"ccccccc"}"#.replace("NOW", &now.to_string())),
        ("Published: Gimbal OS ccccccc.".to_string(), None)
    );
    // HANDOFF-24 r1 F4: published and held together — the rev, and the held
    // line under it.
    assert_eq!(
        show(
            r#"{"state":"published","at":NOW,"rev":"ggggggg","held":[{"what":"Noctalia 5.7.0 and the login screen 1.7.2","why":"rolling-noctalia: x"}]}"#
                .replace("NOW", &now.to_string())
        ),
        (
            "Published: Gimbal OS ggggggg.".to_string(),
            Some(
                "Noctalia 5.7.0 and the login screen 1.7.2 didn't pass Gimbal's checks, so it's held back."
                    .to_string()
            )
        )
    );
    assert_eq!(
        show(
            r#"{"state":"failed","at":NOW,"why":"Kyle's system didn't build: x"}"#
                .replace("NOW", &now.to_string())
        ),
        (
            "The update check couldn't finish. Kyle's system didn't build: x".to_string(),
            None
        )
    );
    // The published update installed: the job has nothing to add.
    std::fs::write(
        &status,
        format!(r#"{{"state":"published","at":{},"rev":"ccccccc"}}"#, now),
    )
    .unwrap();
    std::fs::write(dir.join("flake.lock"), lock_at("ccccccc2222")).unwrap();
    crate::library_page::refresh(&ui.apps);
    assert!(!s.job.is_visible());
}

/// M38 U3 + U6: a prepare skipped for the battery says why in the Library,
/// and the update icon's switch writes its off file (in the stand-in
/// folder) and takes it away again.
#[gtk::test]
fn a_skipped_prepare_says_why_and_the_update_icon_has_a_switch() {
    let (ui, _, dir) = window_with_apps_then("library-skipped", "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
        std::fs::create_dir_all(dir.join("prepared")).unwrap();
        std::fs::write(
            dir.join("prepared/state.json"),
            format!(
                r#"{{"rev":"{NEW_REV}","time":1,"ok":false,"skipped":"battery","message":"x"}}"#
            ),
        )
        .unwrap();
    });
    let s = &ui.apps.system;
    system_lines(&ui);
    assert!(s.prepared.is_visible());
    assert_eq!(
        s.prepared.title(),
        "Not prepared last night: the computer was on battery. It tries again tonight, or install it now."
    );
    assert!(s.update.is_visible(), "install it now");
    // The icon's line says the same.
    assert_eq!(
        crate::library_page::os_line(&ui.apps.source, NEW_REV).words(),
        "Not prepared last night: the computer was on battery. It tries again tonight, or install it now."
    );

    let off = dir.join(gm_core::update_icon::OFF_FILE);
    assert!(s.update_icon.is_active(), "on by default");
    assert_eq!(
        s.update_icon.title(),
        "Show an icon in the bar when updates are ready"
    );
    s.update_icon.set_active(false);
    assert!(off.exists());
    assert!(crate::indicator::switched_off(&ui.apps.source));
    s.update_icon.set_active(true);
    assert!(!off.exists());
}

/// M37: the nightly prepare stopped for space. The Library says so while
/// it's still short, with "Free up space…" to Settings → Storage; "Update
/// now" stopping for space says so too.
#[gtk::test]
fn too_little_space_for_the_next_gimbal_os_is_said_with_a_way_out() {
    let (ui, _, dir) = window_with_apps_then("library-space", "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
        std::fs::create_dir_all(dir.join("prepared")).unwrap();
        std::fs::write(
            dir.join("prepared/state.json"),
            format!(r#"{{"rev":"{NEW_REV}","time":1,"ok":false,"space":{{"need":16620000000,"free":11000000000}},"message":"x"}}"#),
        )
        .unwrap();
        std::fs::write(dir.join("free-bytes"), "11200000000").unwrap();
    });
    let s = &ui.apps.system;
    system_lines(&ui);
    assert!(s.space.is_visible());
    assert_eq!(
        s.space.title(),
        "Not enough free space to get the next Gimbal OS ready. It needs about 17 GB free, and this computer has 11 GB. Your current system stays until the new one is in place, so both need room."
    );
    assert!(s.free_up.is_visible());
    assert!(!s.prepared.is_visible(), "the space row says what happens");
    assert!(s.update.is_visible(), "Update now is still offered");
    assert!(crate::library_page::needs_space(&ui.apps.source, NEW_REV));

    // Free up space… opens Settings → Storage at Free up space, marked.
    ui.tabs.set_visible_child_name("library");
    s.free_up.emit_clicked();
    let (_, page) = ui
        .settings_pages
        .iter()
        .find(|(r, _)| *r == ui.storage_row)
        .unwrap();
    let group = gm_core::settings_search::Setting {
        page: "storage",
        group: "Free up space",
        row: "",
        label: "",
        words: "",
    };
    // Marked as it opens (the mark goes after 1.6 s; late in the whole
    // suite one pass of the main loop here takes about that long, AI2).
    let found = window::find_setting(page, &group).expect("the group");
    assert!(found.has_css_class("search-found"), "the group is marked");
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("settings"));
    assert_eq!(ui.pages.selected_row().as_ref(), Some(&ui.storage_row));

    // Space freed (anywhere): coming back to the Library, the row is gone,
    // before the next night's prepare and without a refresh.
    std::fs::write(dir.join("free-bytes"), "20000000000").unwrap();
    assert!(s.space.is_visible(), "not redrawn yet");
    ui.tabs.set_visible_child_name("library");
    assert!(!s.space.is_visible());
    assert!(!crate::library_page::needs_space(&ui.apps.source, NEW_REV));
    assert_eq!(
        s.prepared.title(),
        "It will be downloaded and built during the update. That can take a while; the computer stays usable."
    );

    // "Update now" stops for space: its own words, with the same button.
    std::fs::write(dir.join("space-short"), "9800000000 4500000000").unwrap();
    s.update.emit_clicked();
    answer_update(&ui, false, "update");
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    spin();
    assert!(s.space.is_visible());
    assert_eq!(
        s.space.title(),
        "Not enough free space for this update. It needs about 9.8 GB free, and this computer has 4.5 GB. Nothing was changed. Free up space, then try again."
    );
    assert!(!s.kernel.is_visible());
    // With room, it updates and the row goes.
    std::fs::remove_file(dir.join("space-short")).unwrap();
    s.update.emit_clicked();
    answer_update(&ui, false, "update");
    assert!(finish(&ui).ok);
    spin();
    assert!(!s.space.is_visible());

    // Without Settings → Storage to open, the row says what to do instead
    // (with a newer version out again).
    std::fs::write(
        dir.join("remote-rev"),
        "ccccccc3333333333333333333333333333333333",
    )
    .unwrap();
    crate::library_page::refresh(&ui.apps);
    settle("the newer version", || s.state.borrow().newer().is_some());
    ui.apps.system.on_free_space.replace(None);
    crate::library_page::after_update(
        &ui.apps,
        false,
        &gm_core::sysupdate::space_update_message(gm_core::sysupdate::Space {
            need: 9_800_000_000,
            free: 4_500_000_000,
        }),
    );
    assert!(!s.free_up.is_visible());
    assert_eq!(
        s.space.title(),
        "Not enough free space for this update. It needs about 9.8 GB free, and this computer has 4.5 GB. Nothing was changed. Delete files you don't need, then try again."
    );
}

#[gtk::test]
fn the_kernel_guard_offers_to_keep_the_kernel() {
    let (ui, _, dir) = window_with_apps_then("library-kernel", "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
        std::fs::write(dir.join("kernel-needed"), "7.4.2").unwrap();
    });
    system_lines(&ui);
    ui.apps.system.update.emit_clicked();
    let (_, body, _) = answer_update(&ui, false, "update");
    assert_eq!(body, "");
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    assert!(
        outcome
            .message
            .starts_with("This update needs Linux 7.4.2, which isn't built yet."),
        "{}",
        outcome.message
    );
    // Nothing changed, and the button is offered with the message.
    assert!(read(dir.join("flake.lock")).contains(OLD_REV));
    let form = ui.apps.progress.borrow().clone();
    if let Some(form) = form {
        form.dialog.force_close();
    }
    settle("the guard's row", || ui.apps.system.kernel.is_visible());
    assert_eq!(ui.apps.system.kernel.title(), outcome.message);
    assert!(ui.apps.system.keep.is_visible());

    ui.apps.system.keep.emit_clicked();
    let (_, body, _) = answer_update(&ui, false, "update");
    assert_eq!(body, "Your current kernel stays.");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert!(read(dir.join("flake.lock")).contains(NEW_REV));
    assert!(read(dir.join("kernel-skip.json")).contains(r#""skip": "7.4.2""#));
    let (_, subtitle) = system_lines(&ui);
    assert_eq!(subtitle, "This is the latest version.");
    assert!(!ui.apps.system.kernel.is_visible());
}

#[gtk::test]
fn a_prepare_that_found_a_kernel_offers_to_keep_it() {
    let (ui, _, _) = window_with_apps_then("library-prepared-kernel", "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
        std::fs::create_dir_all(dir.join("prepared")).unwrap();
        std::fs::write(
            dir.join("prepared/state.json"),
            format!(r#"{{"rev":"{NEW_REV}","time":1,"ok":false,"kernel":"7.4.2","message":"Not prepared"}}"#),
        )
        .unwrap();
        std::fs::write(dir.join("osrelease"), "7.3.6-gimbal\n").unwrap();
    });
    system_lines(&ui);
    assert!(ui.apps.system.kernel.is_visible());
    assert_eq!(
        ui.apps.system.kernel.title(),
        gm_core::sysupdate::kernel_message("7.4.2", "7.3.6")
    );
    assert!(
        !ui.apps.system.prepared.is_visible(),
        "no \"built during the update\" beside the guard"
    );
}

// ---- Flatpaks (P5b) ------------------------------------------------------

/// The Flatpak stand-in in the Apps tab's folder, with `apps` installed and
/// a small Flathub catalog naming their developers.
fn flatpak_fixture(dir: &std::path::Path, apps: &str) -> PathBuf {
    use gm_system::flatpak::testing;
    let f = dir.join("flatpak");
    testing::install(&f);
    std::fs::write(f.join("apps.tsv"), apps).unwrap();
    let catalog = f.join("system/appstream/flathub/x86_64/active");
    std::fs::create_dir_all(&catalog).unwrap();
    // P5c: categories, a description, links and a screenshot each; only
    // Moonlight's screenshot is in the stand-in folder (`shots/`).
    let one = |id: &str, name: &str, dev: &str, verified: bool, licence: &str| {
        let category = match name {
            "Moonlight" | "Steam" => "Game",
            "Spotify" => "AudioVideo",
            _ => "Network",
        };
        let shot = name.to_lowercase();
        format!(
            "<component type=\"desktop-application\"><id>{id}</id><name>{name}</name><summary>About {name}</summary><project_license>{licence}</project_license><description><p>{name} is <em>great</em>.</p><ul><li>One</li><li>Two</li></ul></description><developer><name>{dev}</name></developer><url type=\"homepage\">https://{shot}.example</url><url type=\"bugtracker\">https://{shot}.example/issues</url><categories><category>{category}</category></categories><screenshots><screenshot type=\"default\"><image type=\"source\">https://dl.flathub.org/media/x/{shot}-1_orig.png</image><image type=\"thumbnail\" width=\"752\" height=\"500\">https://dl.flathub.org/media/x/{shot}-1_752x500@1.png</image></screenshot></screenshots><custom><value key=\"flathub::verification::verified\">{verified}</value></custom><releases><release version=\"9.9\" timestamp=\"1796438429\"/></releases><bundle type=\"flatpak\">app/{id}/x86_64/stable</bundle></component>"
        )
    };
    let shots = dir.join("shots");
    std::fs::create_dir_all(&shots).unwrap();
    let pixels = glib::Bytes::from_owned(vec![200u8; 4 * 4 * 4]);
    let texture = gtk::gdk::MemoryTexture::new(4, 4, gtk::gdk::MemoryFormat::R8g8b8a8, &pixels, 16);
    for name in ["moonlight-1_752x500@1.png", "moonlight-1_orig.png"] {
        texture.save_to_png(shots.join(name)).unwrap();
    }
    std::fs::write(
        catalog.join("appstream.xml"),
        format!(
            "<components>{}{}{}{}</components>",
            one(
                "org.localsend.localsend_app",
                "LocalSend",
                "Tien Do Nam",
                true,
                "Apache-2.0"
            ),
            one(
                "com.moonlight_stream.Moonlight",
                "Moonlight",
                "Moonlight Game Streaming Team",
                true,
                "GPL-3.0+"
            ),
            one(
                "com.spotify.Client",
                "Spotify",
                "Spotify AB",
                false,
                "LicenseRef-proprietary"
            ),
            one(
                "com.valvesoftware.Steam",
                "Steam",
                "Valve",
                true,
                "LicenseRef-proprietary"
            ),
        ),
    )
    .unwrap();
    f
}

fn flatpak_rows(ui: &Ui) -> Vec<(String, String)> {
    rows(&ui.apps.list)
        .iter()
        .map(|r| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .filter(|(_, s)| s.starts_with("Flatpak"))
        .collect()
}

fn calls(f: &std::path::Path) -> String {
    std::fs::read_to_string(f.join("calls.log")).unwrap_or_default()
}

#[gtk::test]
fn flatpaks_installed_elsewhere_are_listed_and_outside_changes_show() {
    use gm_system::flatpak::testing::row;
    let mut f = PathBuf::new();
    let (ui, _, _) = window_with_apps_then("flatpak-list", "no-device\n", |dir| {
        f = flatpak_fixture(
            dir,
            &(row(
                "org.localsend.localsend_app",
                "LocalSend",
                "1.18.2",
                "system",
            ) + &row("org.example.Tool", "Tool", "1.0", "user")),
        );
    });
    settle("the Flatpak rows", || {
        flatpak_rows(&ui).len() == 2 && !ui.apps.catalog.borrow().is_empty()
    });
    assert_eq!(
        flatpak_rows(&ui),
        [
            (
                "LocalSend".to_string(),
                "Flatpak · version 1.18.2 · from Tien Do Nam".to_string()
            ),
            (
                "Tool".to_string(),
                "Flatpak · version 1.0 · from an unknown developer · just for you".to_string()
            ),
        ]
    );
    assert!(!ui.apps.empty.is_visible());
    assert!(ui.apps.check_updates.is_visible());

    // Something else (Bazaar, a terminal) installs an app: no click needed.
    let reads = ui.apps.flatpak_reads.get();
    let mut text = std::fs::read_to_string(f.join("apps.tsv")).unwrap();
    text.push_str(&row(
        "com.moonlight_stream.Moonlight",
        "Moonlight",
        "6.2.0",
        "system",
    ));
    std::fs::write(f.join("apps.tsv"), text).unwrap();
    std::fs::write(f.join("system/.changed"), "").unwrap();
    settle("the outside change", || flatpak_rows(&ui).len() == 3);
    assert!(ui.apps.flatpak_reads.get() > reads);
    assert!(flatpak_rows(&ui).iter().any(|(t, s)| t == "Moonlight"
        && s == "Flatpak · version 6.2.0 · from Moonlight Game Streaming Team"));
}

#[gtk::test]
fn removing_a_flatpak_keeps_its_files_unless_asked() {
    use gm_system::flatpak::testing::row;
    let mut f = PathBuf::new();
    let (ui, _, _) = window_with_apps_then("flatpak-remove", "no-device\n", |dir| {
        f = flatpak_fixture(
            dir,
            &(row(
                "org.localsend.localsend_app",
                "LocalSend",
                "1.18.2",
                "system",
            ) + &row("org.example.Tool", "Tool", "1.0", "user")),
        );
    });
    settle("the Flatpak rows", || flatpak_rows(&ui).len() == 2);

    find_button(
        ui.apps.list.upcast_ref(),
        "remove-flatpak-org.localsend.localsend_app",
    )
    .unwrap()
    .emit_clicked();
    let form = ui.apps.flatpak_remove.borrow().clone().expect("the dialog");
    assert!(!form.delete_data.is_active(), "files stay by default");
    form.dialog.emit_by_name::<()>("response", &[&"remove"]);
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(*ui.apps.last_toast.borrow(), "LocalSend is removed.");
    let log = calls(&f);
    assert!(log.contains(
        "uninstall --system --noninteractive -y app/org.localsend.localsend_app/x86_64/stable"
    ));
    assert!(!log.contains("--delete-data"));
    assert!(log.contains("uninstall --system --noninteractive -y --unused"));
    settle("the row to go", || flatpak_rows(&ui).len() == 1);

    find_button(ui.apps.list.upcast_ref(), "remove-flatpak-org.example.Tool")
        .unwrap()
        .emit_clicked();
    let form = ui.apps.flatpak_remove.borrow().clone().unwrap();
    form.delete_data.set_active(true);
    form.dialog.emit_by_name::<()>("response", &[&"remove"]);
    assert!(finish(&ui).ok);
    assert!(calls(&f).contains(
        "uninstall --user --noninteractive -y --delete-data app/org.example.Tool/x86_64/stable"
    ));
    settle("the list to empty", || flatpak_rows(&ui).is_empty());
    assert!(ui.apps.empty.is_visible());
}

#[gtk::test]
fn flatpak_updates_are_offered_one_at_a_time_or_all_together() {
    use gm_system::flatpak::testing::row;
    let mut f = PathBuf::new();
    let (ui, _, _) = window_with_apps_then("flatpak-update", "no-device\n", |dir| {
        f = flatpak_fixture(
            dir,
            &(row(
                "org.localsend.localsend_app",
                "LocalSend",
                "1.18.2",
                "system",
            ) + &row(
                "com.moonlight_stream.Moonlight",
                "Moonlight",
                "6.1.0",
                "system",
            )),
        );
    });
    settle("the Flatpak rows", || flatpak_rows(&ui).len() == 2);
    settle("the first check", || !ui.apps.checking.get());
    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "Your apps are up to date."
    });
    assert!(!ui.apps.update_all.is_visible());

    std::fs::write(
        f.join("updates.tsv"),
        "org.localsend.localsend_app\t1.19.0\tstable\tx86_64\tflathub\tapp/org.localsend.localsend_app/x86_64/stable\ncom.moonlight_stream.Moonlight\t6.2.0\tstable\tx86_64\tflathub\tapp/com.moonlight_stream.Moonlight/x86_64/stable\n",
    )
    .unwrap();
    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "2 updates are available."
    });
    assert!(ui.apps.update_all.is_visible());
    assert!(flatpak_rows(&ui).iter().any(|(t, s)| t == "LocalSend"
        && s == "Flatpak · version 1.18.2 · from Tien Do Nam · Update available: version 1.19.0"));

    find_button(
        ui.apps.list.upcast_ref(),
        "update-flatpak-org.localsend.localsend_app",
    )
    .unwrap()
    .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "LocalSend is updated to version 1.19.0."
    );
    assert!(calls(&f).contains(
        "update --system --noninteractive -y app/org.localsend.localsend_app/x86_64/stable"
    ));
    settle("the new version", || {
        flatpak_rows(&ui)
            .iter()
            .any(|(t, s)| t == "LocalSend" && s == "Flatpak · version 1.19.0 · from Tien Do Nam")
    });
    assert!(!ui.apps.update_all.is_visible(), "one update left");

    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "An update is available."
    });
    // The remaining one, through "Update all" (shown from two updates on).
    std::fs::write(
        f.join("updates.tsv"),
        std::fs::read_to_string(f.join("updates.tsv")).unwrap()
            + "org.example.Other\t2.0\tstable\tx86_64\tflathub\tapp/org.example.Other/x86_64/stable\n",
    )
    .unwrap();
    std::fs::write(
        f.join("apps.tsv"),
        std::fs::read_to_string(f.join("apps.tsv")).unwrap()
            + &row("org.example.Other", "Other", "1.0", "system"),
    )
    .unwrap();
    std::fs::write(f.join("system/.changed"), "x").unwrap();
    settle("the third app", || flatpak_rows(&ui).len() == 3);
    ui.apps.check_updates.emit_clicked();
    settle("the check", || {
        ui.apps.note.label() == "2 updates are available."
    });
    ui.apps.update_all.emit_clicked();
    assert!(finish(&ui).ok);
    assert_eq!(*ui.apps.last_toast.borrow(), "Your Flatpaks are updated.");
    assert!(calls(&f).contains("update --system --noninteractive -y\n"));
    settle("everything updated", || {
        flatpak_rows(&ui)
            .iter()
            .all(|(_, s)| !s.contains("Update available"))
    });
}

fn flathub_app(f: &std::path::Path, id: &str, name: &str, metadata: &str) {
    use gm_system::flatpak::testing::row;
    std::fs::create_dir_all(f.join("info")).unwrap();
    std::fs::create_dir_all(f.join("meta")).unwrap();
    std::fs::write(
        f.join("info").join(id),
        format!("        ID: {id}\n   Version: 6.2.0\nDownload Size: 41.0\u{a0}MB\n"),
    )
    .unwrap();
    std::fs::write(f.join("meta").join(id), metadata).unwrap();
    std::fs::write(
        f.join("available.tsv"),
        std::fs::read_to_string(f.join("available.tsv")).unwrap_or_default()
            + &row(id, name, "6.2.0", "system"),
    )
    .unwrap();
}

fn flatpak_preview(ui: &Ui) -> Rc<crate::flatpak_ui::FlatpakForm> {
    settle("the preview", || ui.apps.flatpak_preview.borrow().is_some());
    ui.apps.flatpak_preview.borrow().clone().unwrap()
}

#[gtk::test]
fn a_flatpakref_opens_the_preview_with_its_access_and_installs() {
    let mut f = PathBuf::new();
    let (ui, _, dir) = window_with_apps_then("flatpak-ref", "no-device\n", |dir| {
        f = flatpak_fixture(dir, "");
    });
    settle("the catalog", || !ui.apps.catalog.borrow().is_empty());
    flathub_app(
        &f,
        "com.moonlight_stream.Moonlight",
        "Moonlight",
        "[Context]\nshared=network;\nsockets=x11;\ndevices=all;\nfilesystems=home;\n",
    );
    let file = dir.join("com.moonlight_stream.Moonlight.flatpakref");
    std::fs::write(
        &file,
        "[Flatpak Ref]\nName=com.moonlight_stream.Moonlight\nBranch=stable\nTitle=Moonlight\nUrl=https://dl.flathub.org/repo/\nIsRuntime=false\n",
    )
    .unwrap();
    crate::apps_page::open_file(&ui.apps, &file);
    let form = flatpak_preview(&ui);
    assert_eq!(form.dialog.heading().unwrap(), "Install “Moonlight”?");
    assert_eq!(
        form.access,
        [
            "Can read and change everything in your home folder",
            "Can use all devices (cameras, game controllers, USB devices)",
            "Can use the internet",
            "Uses the older X11 display system, where apps can see other windows",
        ]
    );
    let shown: Vec<String> = rows_in(form.dialog.upcast_ref())
        .iter()
        .map(|r| format!("{}: {}", r.title(), r.subtitle().unwrap_or_default()))
        .collect();
    assert!(
        shown.contains(
            &"Developer: Moonlight Game Streaming Team · Verified by Flathub".to_string()
        ),
        "{shown:?}"
    );
    assert!(shown.contains(&"Licence: Open source".to_string()));
    assert!(shown.contains(&"Download size: 41.0 MB".to_string()));
    assert!(shown.contains(&"Version: 6.2.0".to_string()));
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(*ui.apps.last_toast.borrow(), "Moonlight is installed.");
    assert!(calls(&f).contains(
        "install --system --noninteractive -y flathub app/com.moonlight_stream.Moonlight/x86_64/stable"
    ));
    settle("the new row", || flatpak_rows(&ui).len() == 1);
    crate::flatpak_ui::launch(&ui.apps, "com.moonlight_stream.Moonlight").unwrap();
    assert_eq!(
        read(dir.join("launched.log")),
        "com.moonlight_stream.Moonlight\n"
    );

    // Opened again: already installed, nothing to do.
    crate::apps_page::open_file(&ui.apps, &file);
    let form = flatpak_preview(&ui);
    assert_eq!(
        form.dialog.heading().unwrap(),
        "“Moonlight” is already installed"
    );
    assert!(!form.dialog.is_response_enabled("install"));
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

/// Every action row inside a widget.
fn rows_in(w: &gtk::Widget) -> Vec<adw::ActionRow> {
    let mut out = Vec::new();
    if let Ok(r) = w.clone().downcast::<adw::ActionRow>() {
        out.push(r);
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        out.extend(rows_in(&c));
        child = c.next_sibling();
    }
    out
}

#[gtk::test]
fn other_remotes_and_refusals_are_said_plainly() {
    let mut f = PathBuf::new();
    let (ui, _, dir) = window_with_apps_then("flatpak-refuse", "no-device\n", |dir| {
        f = flatpak_fixture(dir, "");
    });
    let file = dir.join("other.flatpakref");
    std::fs::write(
        &file,
        "[Flatpak Ref]\nName=org.example.App\nUrl=https://example.com/repo/\n",
    )
    .unwrap();
    crate::apps_page::open_file(&ui.apps, &file);
    settle("the note", || {
        ui.apps.note.label() == "Gimbal only installs Flatpaks from Flathub."
    });
    assert!(ui.apps.flatpak_preview.borrow().is_none());

    settle("the catalog", || !ui.apps.catalog.borrow().is_empty());
    flathub_app(
        &f,
        "com.spotify.Client",
        "Spotify",
        "[Context]\nshared=network;\n",
    );
    std::fs::write(f.join("fail"), "").unwrap();
    crate::flatpak_ui::open_flatpak(&ui.apps, "com.spotify.Client", "stable");
    let form = flatpak_preview(&ui);
    let shown: Vec<String> = rows_in(form.dialog.upcast_ref())
        .iter()
        .map(|r| format!("{}: {}", r.title(), r.subtitle().unwrap_or_default()))
        .collect();
    assert!(
        shown.contains(&"Developer: Spotify AB".to_string()),
        "{shown:?}"
    );
    assert!(shown.contains(&"Licence: Not open source".to_string()));
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    assert_eq!(
        outcome.message,
        "You didn't allow the change. Flatpak's output is under Details."
    );
    assert!(flatpak_rows(&ui).is_empty());
}

// ---- One search (P5b part 3) ---------------------------------------------

/// The Flatpak fixture plus gimbal-nix's index (Moonlight and Spotify on the
/// hand list) and a small NixOS package list.
fn search_fixture(dir: &std::path::Path) -> PathBuf {
    let f = flatpak_fixture(dir, "");
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1,
            "flathub":{
              "com.moonlight_stream.Moonlight":{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0","description":"Play your PC games on almost any device"},
              "com.spotify.Client":{"attr":"spotify","name":"Spotify","version":"1.2.95","description":"Play music","unfree":true}},
            "needsSetup":["steam","docker"],
            "recipes":{
              "steam":{"name":"Steam","summary":"Valve's game store and launcher.","changes":["Install Steam with the 32-bit graphics and libraries games need","Let controllers work"],"flathub":"com.valvesoftware.Steam"},
              "docker":{"name":"Docker","summary":"Runs containers.","changes":["Turn on the Docker service","Add you to the docker group"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("nixpkgs-packages.json"),
        r#"{"version":1,"rev":"x","packages":{
            "moonlight-qt":["moonlight-qt","6.2.0","Play your PC games on almost any device","https://moonlight-stream.org","moonlight",0],
            "moonlight-embedded":["moonlight-embedded","2.7.1","Open source implementation of NVIDIA's GameStream","https://github.com/moonlight-stream/moonlight-embedded","moonlight",0],
            "spotify":["spotify","1.2.95","Play music","https://www.spotify.com/","spotify",1],
            "steam":["steam","1.0","Digital distribution platform","","steam",1]}}"#,
    )
    .unwrap();
    f
}

fn search(ui: &Ui, text: &str) -> gm_core::search::Results {
    settle("the search index", || {
        ui.apps.search.index.borrow().is_some()
    });
    ui.apps.search.entry.set_text(text);
    let want = text.to_string();
    settle("the results", || {
        ui.apps.search.entry.text() == want
            && (!ui.apps.search.last.borrow().apps.is_empty() || ui.apps.search.status.is_visible())
    });
    ui.apps.search.last.borrow().clone()
}

fn result_rows(ui: &Ui) -> Vec<(String, String)> {
    rows(&ui.apps.search.results)
        .iter()
        .map(|r| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// Opens the first result's page and waits for Flathub's details.
fn open_first(ui: &Ui) -> Rc<crate::app_page::AppPage> {
    rows(&ui.apps.search.results)[0].emit_activate();
    page_open(ui)
}

fn page_open(ui: &Ui) -> Rc<crate::app_page::AppPage> {
    settle("the app page", || ui.apps.app_page.borrow().is_some());
    let ap = ui.apps.app_page.borrow().clone().unwrap();
    settle("Flathub's details", || {
        *ap.remote.borrow() != crate::app_page::Remote::Checking
    });
    assert_eq!(
        ap.nav.visible_page().and_then(|p| p.tag()).as_deref(),
        Some("app")
    );
    ap
}

fn kinds(ap: &crate::app_page::AppPage) -> Vec<(gm_core::page::Kind, bool, gm_core::page::Button)> {
    ap.model
        .borrow()
        .as_ref()
        .unwrap()
        .kinds
        .iter()
        .map(|k| (k.kind, k.recommended, k.button))
        .collect()
}

fn click(ap: &crate::app_page::AppPage, name: &str) {
    find_button(ap.kinds.upcast_ref(), name)
        .unwrap_or_else(|| panic!("no button {name}"))
        .emit_clicked();
}

/// Closes the open app page, in whichever tab it is.
fn back(ui: &Ui) {
    let open = ui.apps.app_page.borrow().clone();
    let (nav, root) = match open {
        Some(ap) if ap.nav == ui.apps.library_nav => (ui.apps.library_nav.clone(), "library"),
        _ => (ui.apps.nav.clone(), "store"),
    };
    nav.pop();
    settle("the page to close", || {
        nav.visible_page().and_then(|p| p.tag()).as_deref() == Some(root)
    });
}

#[gtk::test]
fn a_result_opens_its_page_and_installs_the_recommended_kind() {
    use gm_core::page::{Button, Kind};
    let (ui, _, dir) = window_with_apps_then("page-nix", "no-device\n", |dir| {
        search_fixture(dir);
    });
    settle("the catalog", || !ui.apps.catalog.borrow().is_empty());
    let r = search(&ui, "moon");
    assert_eq!(
        result_rows(&ui),
        [(
            "Moonlight".to_string(),
            "NixOS · Flatpak · About Moonlight".to_string()
        )]
    );
    // The list is in the Library tab now (S4): searching leaves it be.
    assert!(ui.apps.installed_group.is_visible());
    assert!(
        !ui.apps.browse_group.is_visible(),
        "no browsing while searching"
    );
    let more: Vec<&str> = r.more_from_nixos.iter().map(|p| p.attr.as_str()).collect();
    assert_eq!(more, ["moonlight-embedded"]);

    let ap = open_first(&ui);
    assert_eq!(
        kinds(&ap),
        [
            (Kind::Nix, true, Button::Install),
            (Kind::Flatpak, false, Button::Install)
        ]
    );
    assert_eq!(ap.developer.label(), "from Moonlight Game Streaming Team");
    let flatpak_lines: Vec<String> = rows_in(ap.kinds.upcast_ref())
        .iter()
        .map(|r| r.title().to_string())
        .collect();
    assert!(
        flatpak_lines.contains(&"The Flatpak is newer. Choose it if you need what's new.".into()),
        "{flatpak_lines:?}"
    );
    assert!(flatpak_lines.contains(&"Verified by Flathub".into()));
    // The screenshot arrived from the stand-in folder.
    settle("the screenshot", || ap.shots_group.is_visible());
    assert_eq!(ap.carousel.n_pages(), 1);
    // About: the description's markup and the links.
    assert!(find_label(
        ap.about_group.upcast_ref(),
        "Moonlight is <i>great</i>."
    ));
    assert!(find_label(ap.about_group.upcast_ref(), "•  One"));
    let about: Vec<(String, String)> = rows_in(ap.about_group.upcast_ref())
        .iter()
        .map(|r| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert_eq!(
        about,
        [
            (
                "Website".to_string(),
                "https://moonlight.example".to_string()
            ),
            (
                "Report a problem".to_string(),
                "https://moonlight.example/issues".to_string()
            ),
            ("Licence".to_string(), "Open source (GPL-3.0+)".to_string()),
            ("Last updated Dec 5, 2026".to_string(), String::new()),
        ]
    );
    rows_in(ap.about_group.upcast_ref())[0].emit_activate();
    assert_eq!(read(dir.join("opened.log")), "https://moonlight.example\n");

    // Install from the page: no other question (G6).
    click(&ap, "install-nix");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(*ui.apps.last_toast.borrow(), "Moonlight is installed.");
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert_eq!(
        apps.nix("moonlight-qt").unwrap().instead_of,
        "com.moonlight_stream.Moonlight"
    );
    settle("the page to follow", || {
        kinds(&ap)
            == [
                (Kind::Nix, true, Button::None),
                (Kind::Flatpak, false, Button::SwitchTo),
            ]
    });
    // Open: its desktop file, found by the package's program.
    assert!(find_button(ap.kinds.upcast_ref(), "open-nix").is_none());
    std::fs::create_dir_all(dir.join("applications")).unwrap();
    std::fs::write(
        dir.join("applications/com.moonlight_stream.Moonlight.desktop"),
        "[Desktop Entry]\nName=Moonlight\nExec=moonlight\n",
    )
    .unwrap();
    crate::app_page::redraw(&ui.apps);
    click(&ap, "open-nix");
    assert_eq!(
        read(dir.join("launched.log")),
        "com.moonlight_stream.Moonlight.desktop\n"
    );

    // Back: the same search and results, which now say "Installed".
    back(&ui);
    assert!(ui.apps.app_page.borrow().is_none());
    assert_eq!(ui.apps.search.entry.text(), "moon");
    settle("the result to say so", || {
        rows(&ui.apps.search.results)
            .first()
            .is_some_and(|r| find_label(r.upcast_ref(), "Installed"))
    });

    // Nothing found, then the list and Browse are back.
    search(&ui, "zzzz nothing");
    assert_eq!(
        ui.apps.search.status.label(),
        "No apps found for “zzzz nothing”."
    );
    ui.apps.search.entry.set_text("");
    settle("the list", || ui.apps.installed_group.is_visible());
    assert!(ui.apps.browse_group.is_visible());
    assert!(!ui.apps.search.results_group.is_visible());
    assert_eq!(app_titles(&ui), ["Moonlight"]);
}

fn find_label(w: &gtk::Widget, text: &str) -> bool {
    if let Ok(l) = w.clone().downcast::<gtk::Label>()
        && l.label() == text
    {
        return true;
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if find_label(&c, text) {
            return true;
        }
        child = c.next_sibling();
    }
    false
}

#[gtk::test]
fn switching_kinds_installs_first_then_removes_and_lists_one_row() {
    use gm_core::page::{Button, Kind};
    use gm_system::flatpak::testing::row;
    let mut f = PathBuf::new();
    let (ui, _, dir) = window_with_apps_then("page-switch", "no-device\n", |dir| {
        f = search_fixture(dir);
    });
    settle("the catalog", || !ui.apps.catalog.borrow().is_empty());
    flathub_app(
        &f,
        "com.spotify.Client",
        "Spotify",
        "[Context]\nshared=network;\n",
    );
    search(&ui, "spotify");
    let ap = open_first(&ui);
    assert!(
        !ap.shots_group.is_visible(),
        "its screenshot isn't there: no section"
    );
    assert!(
        rows_in(ap.kinds.upcast_ref())
            .iter()
            .any(|r| r.widget_name() == "access"
                && r.title() == "What it can reach:\n• Can only see files you give it\n• Can use the internet")
    );
    let subtitle = |kind: Kind| -> String {
        ap.model
            .borrow()
            .as_ref()
            .unwrap()
            .row(kind)
            .unwrap()
            .subtitle
            .clone()
    };
    assert_eq!(
        subtitle(Kind::Nix),
        "Version 1.2.95 · from NixOS · Not open source"
    );
    click(&ap, "install-flatpak");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(*ui.apps.last_toast.borrow(), "Spotify is installed.");
    settle("the page to follow", || {
        kinds(&ap)
            == [
                (Kind::Nix, true, Button::SwitchTo),
                (Kind::Flatpak, false, Button::None),
            ]
    });

    // Switch to the NixOS version: installed first, then the Flatpak goes.
    click(&ap, "switch-nix");
    let dialog = ui
        .apps
        .switch_dialog
        .borrow()
        .clone()
        .expect("the question");
    assert_eq!(
        dialog.heading().unwrap(),
        "Switch Spotify to the NixOS version?"
    );
    assert_eq!(
        dialog.body(),
        "Gimbal installs the NixOS version, then removes the Flatpak. The Flatpak's settings and files stay in your home folder (~/.var/app/com.spotify.Client), but the NixOS version keeps its own and may not use them."
    );
    dialog.emit_by_name::<()>("response", &[&"switch"]);
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Spotify is now the NixOS version."
    );
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert_eq!(
        apps.nix("spotify").unwrap().instead_of,
        "com.spotify.Client"
    );
    let log = calls(&f);
    assert!(
        log.contains("uninstall --system --noninteractive -y app/com.spotify.Client/x86_64/stable"),
        "{log}"
    );
    assert!(!log.contains("--delete-data"), "its files stay");
    settle("one row for Spotify", || app_titles(&ui) == ["Spotify"]);

    // A switch whose install fails removes nothing.
    std::fs::write(f.join("fail"), "").unwrap();
    settle("the page to follow", || {
        kinds(&ap)
            == [
                (Kind::Nix, true, Button::None),
                (Kind::Flatpak, false, Button::SwitchTo),
            ]
    });
    click(&ap, "switch-flatpak");
    let dialog = ui.apps.switch_dialog.borrow().clone().unwrap();
    assert!(dialog.body().ends_with(
        "Your settings stay in your home folder, but the Flatpak keeps its own (~/.var/app/com.spotify.Client) and may not use them."
    ));
    dialog.emit_by_name::<()>("response", &[&"switch"]);
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    assert!(
        outcome
            .message
            .ends_with("The NixOS version is still installed."),
        "{}",
        outcome.message
    );
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert!(apps.nix("spotify").is_some());
    let form = ui.apps.progress.borrow().clone();
    if let Some(form) = form {
        form.dialog.force_close();
    }
    std::fs::remove_file(f.join("fail")).unwrap();

    // Both installed (one from elsewhere): one row naming both, whose page
    // shows both installed and nothing to install.
    let mut text = std::fs::read_to_string(f.join("apps.tsv")).unwrap();
    text.push_str(&row("com.spotify.Client", "Spotify", "6.2.0", "system"));
    std::fs::write(f.join("apps.tsv"), text).unwrap();
    std::fs::write(f.join("system/.changed"), "").unwrap();
    back(&ui);
    ui.apps.search.entry.set_text("");
    settle("one row naming both", || {
        rows(&ui.apps.list).iter().any(|r| {
            r.title() == "Spotify" && r.subtitle().unwrap_or_default() == "NixOS and Flatpak"
        })
    });
    assert_eq!(app_titles(&ui), ["Spotify"]);
    rows(&ui.apps.list)[0].emit_activate();
    let ap = page_open(&ui);
    assert_eq!(
        kinds(&ap),
        [
            (Kind::Nix, true, Button::None),
            (Kind::Flatpak, false, Button::None)
        ]
    );
    assert_eq!(ap.model.borrow().as_ref().unwrap().installed().len(), 2);
    assert!(find_button(ap.kinds.upcast_ref(), "remove-nix").is_some());
    assert!(find_button(ap.kinds.upcast_ref(), "remove-flatpak").is_some());
}

#[gtk::test]
fn other_nixos_packages_open_a_page_of_their_own() {
    use gm_core::page::{Button, Kind};
    let (ui, _, dir) = window_with_apps_then("page-more", "no-device\n", |dir| {
        search_fixture(dir);
    });
    search(&ui, "moonlight");
    rows_in(ui.apps.search.more_group.upcast_ref())
        .into_iter()
        .find(|r| r.widget_name() == "more-moonlight-embedded")
        .expect("the package's row")
        .emit_activate();
    let ap = page_open(&ui);
    assert_eq!(kinds(&ap), [(Kind::Nix, true, Button::Install)]);
    let about: Vec<String> = rows_in(ap.about_group.upcast_ref())
        .iter()
        .map(|r| r.title().to_string())
        .collect();
    assert_eq!(about, ["Website", "Licence"]);
    click(&ap, "install-nix");
    assert!(finish(&ui).ok);
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert_eq!(apps.nix("moonlight-embedded").unwrap().version, "2.7.1");
    // In the list, its row opens the same page.
    back(&ui);
    ui.apps.search.entry.set_text("");
    settle("the list", || app_titles(&ui) == ["moonlight-embedded"]);
    rows(&ui.apps.list)[0].emit_activate();
    let ap = page_open(&ui);
    assert_eq!(kinds(&ap), [(Kind::Nix, true, Button::None)]);
}

#[gtk::test]
fn apps_that_need_setup_are_offered_through_their_recipe() {
    use gm_core::page::{Button, Kind};
    let (ui, _, dir) = window_with_apps_then("page-recipe", "no-device\n", |dir| {
        search_fixture(dir);
    });
    settle("the catalog", || !ui.apps.catalog.borrow().is_empty());
    let r = search(&ui, "steam");
    assert_eq!(
        result_rows(&ui)[0],
        (
            "Steam".to_string(),
            "NixOS (set up by Gimbal) · Flatpak · About Steam".to_string()
        )
    );
    assert!(r.more_from_nixos.is_empty(), "never the plain package");
    let ap = open_first(&ui);
    assert_eq!(
        kinds(&ap),
        [
            (Kind::Recipe, true, Button::Install),
            (Kind::Flatpak, false, Button::Install)
        ]
    );
    let lines: Vec<String> = rows_in(ap.kinds.upcast_ref())
        .iter()
        .map(|r| r.title().to_string())
        .collect();
    assert!(
        lines.contains(&"Let controllers work".to_string()),
        "{lines:?}"
    );
    click(&ap, "install-recipe");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(*ui.apps.last_toast.borrow(), "Steam is set up.");
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    let steam = apps.recipes.iter().find(|r| r.id == "steam").unwrap();
    assert_eq!(steam.instead_of, "com.valvesoftware.Steam");
    assert_eq!(
        steam.users,
        [std::env::var("USER").unwrap_or_else(|_| "tester".into())]
    );

    // A recipe with no Flatpak: one kind, what it changes, and Set up.
    back(&ui);
    search(&ui, "docker");
    assert_eq!(
        result_rows(&ui)[0].1,
        "NixOS (set up by Gimbal) · Runs containers."
    );
    let ap = open_first(&ui);
    assert_eq!(kinds(&ap), [(Kind::Recipe, true, Button::Install)]);
    let changes: Vec<String> = rows_in(ap.kinds.upcast_ref())
        .iter()
        .map(|r| r.title().to_string())
        .collect();
    let at = |text: &str| changes.iter().position(|c| c == text);
    assert!(
        at("Turn on the Docker service") < at("Add you to the docker group")
            && at("Turn on the Docker service").is_some(),
        "{changes:?}"
    );
    click(&ap, "install-recipe");
    assert!(finish(&ui).ok);
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert!(apps.recipes.iter().any(|r| r.id == "docker"));
}

#[gtk::test]
fn browsing_a_category_lists_each_app_once() {
    let (ui, _, _) = window_with_apps_then("page-browse", "no-device\n", |dir| {
        search_fixture(dir);
    });
    settle("Browse", || ui.apps.browse_group.is_visible());
    let row = rows(&ui.apps.browse_list)
        .into_iter()
        .find(|r| r.widget_name() == "category-Game")
        .expect("Games");
    assert_eq!(row.title(), "Games");
    row.emit_activate();
    settle("the category page", || {
        ui.apps
            .category_page
            .borrow()
            .as_ref()
            .is_some_and(|c| c.pending.get() == 0)
    });
    let cp = ui.apps.category_page.borrow().clone().unwrap();
    assert_eq!(
        rows(&cp.list)
            .iter()
            .map(|r| (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string()
            ))
            .collect::<Vec<_>>(),
        [
            (
                "Moonlight".to_string(),
                "NixOS · Flatpak · About Moonlight".to_string()
            ),
            (
                "Steam".to_string(),
                "NixOS (set up by Gimbal) · Flatpak · About Steam".to_string()
            ),
        ]
    );
    // An app's page from here, then back to the category, then the list.
    rows(&cp.list)[1].emit_activate();
    let ap = page_open(&ui);
    assert_eq!(ap.app.borrow().name, "Steam");
    ui.apps.nav.pop();
    settle("the category again", || {
        ui.apps.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some("category")
    });
    assert!(ui.apps.app_page.borrow().is_none());
    back(&ui);
    assert!(ui.apps.category_page.borrow().is_none());
}

// ---- Updates for imported .debs (P5d) ---------------------------------------

/// An imported Slack and Webex in `apps.json`, Gimbal's hand list naming
/// Slack's apt repository and Webex's fixed link, and the stand-in web
/// with a newer Slack.
fn deb_updates_fixture(dir: &std::path::Path, slack_file: &str) {
    std::fs::write(
        dir.join("apps.json"),
        r#"{"version":1,"debs":[
          {"id":"slack-desktop","version":"4.53.292","maintainer":"Slack <s@slack.com>","summary":"Slack","file":"slack-desktop-4.53.292-amd64.deb","sha256":"00","size":1,"depends":[],"mode":"patch"},
          {"id":"webex","version":"46.10.0.36042","maintainer":"Cisco <w@webex.com>","summary":"Webex","file":"Webex.deb","sha256":"00","size":1,"depends":[],"mode":"patch"},
          {"id":"mystery-app","version":"1.0","maintainer":"Someone <x@y.z>","summary":"Mystery","file":"mystery.deb","sha256":"00","size":1,"depends":[],"mode":"patch"}]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1,"debUpdates":{
          "slack-desktop":{"apt":{"repo":"https://packagecloud.io/slacktechnologies/slack/debian","dist":"jessie","component":"main"}},
          "webex":{"fixed":"https://binaries.webex.com/WebexDesktop-Ubuntu-Official-Package/Webex.deb"}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("web.json"),
        serde_json::json!({
            "https://packagecloud.io/slacktechnologies/slack/debian/dists/jessie/main/binary-amd64/Packages":
                format!("Package: slack-desktop\nVersion: 4.54.1\nArchitecture: amd64\nFilename: pool/s/{slack_file}\nSHA256: 4444444444444444444444444444444444444444444444444444444444444444\n"),
            "https://example.com/mystery/dists/stable/main/binary-amd64/Packages":
                "Package: mystery-app\nVersion: 1.2\nArchitecture: amd64\nFilename: pool/m/mystery-app_1.2_amd64.deb\n",
            "https://example.com/other/dists/stable/main/binary-amd64/Packages":
                "Package: something-else\nVersion: 9\nArchitecture: amd64\nFilename: pool/s/x.deb\n",
        })
        .to_string(),
    )
    .unwrap();
}

fn deb_subtitle(ui: &Ui, title: &str) -> String {
    rows(&ui.apps.list)
        .iter()
        .find(|r| r.title() == title)
        .map(|r| r.subtitle().unwrap_or_default().to_string())
        .unwrap_or_default()
}

#[gtk::test]
fn a_deb_update_is_offered_checked_and_installed() {
    let (ui, _, dir) = window_with_apps_then("deb-update", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
    });
    assert!(ui.apps.check_updates.is_visible(), ".debs can be checked");
    // The window's own first check, then "Check for updates".
    settle("the first check", || {
        deb_subtitle(&ui, "Slack").ends_with("Update available: version 4.54.1")
    });
    settle("the button", || !ui.apps.checking.get());
    ui.apps.check_updates.emit_clicked();
    // M54 C: the app nobody checked is named, on its row too.
    settle("the note", || {
        ui.apps.note.label() == "An update is available. Gimbal can't check Mystery for updates."
    });
    assert!(deb_subtitle(&ui, "Mystery").ends_with("Can't be checked for updates"));
    assert!(!deb_subtitle(&ui, "Webex").contains("checked for updates"));
    let update = find_button(ui.apps.list.upcast_ref(), "update-slack-desktop").expect("Update");
    update.emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Slack is updated to version 4.54.1."
    );
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert_eq!(apps.deb("slack-desktop").unwrap().version, "4.54.1");
    // Webex isn't checked daily (weekly, by downloading); the unknown app
    // isn't guessed at.
    let cache = read(dir.join("deb-updates.json"));
    let checks: std::collections::BTreeMap<String, gm_system::deb_update::DebCheck> =
        serde_json::from_str(&cache).unwrap();
    assert!(checks["webex"].weekly && checks["webex"].available.is_none());
    assert_eq!(checks["mystery-app"].source, "");
}

/// M54 A and C: an app off Gimbal's list whose own updater names a feed is
/// checked there; when the feed can't be read, it's said, never "up to
/// date".
#[gtk::test]
fn an_apps_own_update_feed_is_checked() {
    let feed = "https://example.com/up/latest-linux.yml";
    let web = |dir: &std::path::Path, version: &str| {
        let sum = format!("{}==", "A".repeat(86));
        let body = format!(
            "version: {version}\nfiles:\n  - url: mystery-app-{version}-amd64.deb\n    sha512: {sum}\n"
        );
        std::fs::write(
            dir.join("web.json"),
            serde_json::json!({ feed: body }).to_string(),
        )
        .unwrap();
    };
    let (ui, _, dir) = window_with_apps_then("deb-own-feed", "no-device\n", |dir| {
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"debs":[{"id":"mystery-app","version":"1.0","maintainer":"Someone <x@y.z>","summary":"Mystery","file":"mystery.deb","sha256":"00","size":1,"depends":[],"mode":"patch"}]}"#,
        )
        .unwrap();
        // The installed app, as the system links it.
        let package = dir.join("store/abc-mystery-app-1.0");
        std::fs::create_dir_all(package.join("share/applications")).unwrap();
        std::fs::create_dir_all(package.join("opt/Mystery/resources")).unwrap();
        std::fs::write(package.join("share/applications/m.desktop"), "").unwrap();
        std::fs::write(
            package.join("opt/Mystery/resources/app-update.yml"),
            "provider: generic\nurl: https://example.com/up\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("sw/share/applications")).unwrap();
        std::os::unix::fs::symlink(
            package.join("share/applications/m.desktop"),
            dir.join("sw/share/applications/m.desktop"),
        )
        .unwrap();
        web(dir, "1.2");
    });
    settle("the first check", || {
        deb_subtitle(&ui, "Mystery").ends_with("Update available: version 1.2")
    });
    settle("the check to end", || !ui.apps.checking.get());
    web(&dir, "1.0");
    ui.apps.check_updates.emit_clicked();
    settle("up to date", || {
        ui.apps.note.label() == "Your apps are up to date."
    });
    settle("the check to end", || !ui.apps.checking.get());
    std::fs::write(dir.join("web.json"), "{}").unwrap();
    ui.apps.check_updates.emit_clicked();
    settle("the failure", || {
        ui.apps.note.label() == "Couldn't check Mystery just now."
    });
    assert!(deb_subtitle(&ui, "Mystery").ends_with("Couldn't check for updates"));
}

#[gtk::test]
fn a_download_that_isnt_this_app_installs_nothing() {
    let (ui, _, dir) = window_with_apps_then("deb-wrong", "no-device\n", |dir| {
        deb_updates_fixture(dir, "wrong-package_4.54.1_amd64.deb");
    });
    settle("the check", || {
        find_button(ui.apps.list.upcast_ref(), "update-slack-desktop").is_some()
    });
    find_button(ui.apps.list.upcast_ref(), "update-slack-desktop")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    assert!(
        outcome
            .message
            .starts_with("The download wasn't what Gimbal expected"),
        "{}",
        outcome.message
    );
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert_eq!(apps.deb("slack-desktop").unwrap().version, "4.53.292");
    let form = ui.apps.progress.borrow().clone();
    if let Some(f) = form {
        f.dialog.force_close();
    }
}

/// The installed app's page.
fn open_installed(ui: &Ui, title: &str) -> Rc<crate::app_page::AppPage> {
    settle("the list", || {
        rows(&ui.apps.list).iter().any(|r| r.title() == title)
    });
    rows(&ui.apps.list)
        .into_iter()
        .find(|r| r.title() == title)
        .unwrap()
        .emit_activate();
    settle("the app page", || ui.apps.app_page.borrow().is_some());
    ui.apps.app_page.borrow().clone().unwrap()
}

fn source_form(ui: &Ui) -> Rc<crate::app_page::SourceForm> {
    settle("the source dialog", || {
        ui.apps.source_form.borrow().is_some()
    });
    ui.apps.source_form.borrow().clone().unwrap()
}

#[gtk::test]
fn a_source_the_user_sets_is_checked_saved_and_forgotten() {
    use gm_core::page::DebCheck;
    let (ui, _, dir) = window_with_apps_then("deb-source", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    let ap = open_installed(&ui, "Mystery");
    let deb_row = || {
        ap.model
            .borrow()
            .as_ref()
            .unwrap()
            .row(gm_core::page::Kind::Deb)
            .cloned()
            .unwrap()
    };
    assert_eq!(deb_row().deb_check, DebCheck::Unknown);
    assert!(
        find_button(ap.kinds.upcast_ref(), "agent-ask-deb-source").is_none(),
        "assistant off"
    );
    find_button(ap.kinds.upcast_ref(), "set-deb-source")
        .unwrap()
        .emit_clicked();
    let form = source_form(&ui);
    // Another package's repository: refused.
    form.entry
        .set_text("deb https://example.com/other stable main");
    form.check.emit_clicked();
    settle("the check", || form.status.label().contains("doesn't list"));
    assert!(!form.dialog.is_response_enabled("save"));
    // Its own: found, then saved.
    form.entry
        .set_text("deb [signed-by=/x.gpg] https://example.com/mystery stable main");
    form.check.emit_clicked();
    settle("the check", || form.dialog.is_response_enabled("save"));
    assert_eq!(
        form.status.label(),
        "Found version 1.2 at its apt repository at example.com."
    );
    form.dialog.emit_by_name::<()>("response", &[&"save"]);
    let saved = read(dir.join("deb-sources.json"));
    assert!(saved.contains("https://example.com/mystery"), "{saved}");
    settle("the page to follow", || {
        matches!(deb_row().deb_check, DebCheck::Known(_))
    });
    settle("the update", || {
        deb_row().state == gm_core::page::State::UpdateAvailable("1.2".into())
    });
    find_button(ap.kinds.upcast_ref(), "forget-deb-source")
        .unwrap()
        .emit_clicked();
    assert!(!read(dir.join("deb-sources.json")).contains("mystery"));
    settle("unknown again", || deb_row().deb_check == DebCheck::Unknown);
}

#[gtk::test]
fn the_assistant_suggests_a_source_from_its_training_and_gimbal_checks_it() {
    let (ui, _, dir) = window_with_apps_then("deb-assistant", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
        std::fs::write(
            dir.join("assistant.json"),
            r#"{"enabled":true,"provider":"compatible","model":"qwen3","endpoint":"http://127.0.0.1:11434/v1"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("assistant-fake")).unwrap();
        std::fs::write(
            dir.join("assistant-fake/source.json"),
            r#"{"kind":"apt","url":"https://example.com/mystery","dist":"stable","component":"main","asset":"","why":"Its install page lists this repository."}"#,
        )
        .unwrap();
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    let ap = open_installed(&ui, "Mystery");
    find_button(ap.kinds.upcast_ref(), "agent-ask-deb-source")
        .expect("Ask the assistant")
        .emit_clicked();
    // This provider can't search the web: no question, the training note.
    assert!(ui.apps.web_dialog.borrow().is_none());
    let form = source_form(&ui);
    settle("the suggestion, checked", || {
        form.dialog.is_response_enabled("save")
    });
    let said = form.status.label().to_string();
    assert!(
        said.starts_with("The assistant suggests this: Its install page lists this repository."),
        "{said}"
    );
    assert!(said.contains("From the assistant's training, not the web: it may be out of date."));
    assert!(
        said.ends_with("Found version 1.2 at its apt repository at example.com."),
        "{said}"
    );
    assert_eq!(
        form.entry.text(),
        "deb https://example.com/mystery stable main"
    );
    let asked = read(dir.join("assistant-fake/last-source-request.txt"));
    assert!(
        asked.starts_with("web=false director=false\n")
            && asked.contains("\"debian_package\": \"mystery-app\"")
    );
}

#[gtk::test]
fn the_web_question_asks_once_or_always() {
    let (ui, _, dir) = window_with_apps_then("deb-web", "no-device\n", |dir| {
        std::fs::write(
            dir.join("assistant.json"),
            r#"{"enabled":true,"provider":"claude-code"}"#,
        )
        .unwrap();
    });
    let got: Rc<std::cell::Cell<Option<bool>>> = Rc::default();
    let g = got.clone();
    crate::app_page::web_question(&ui.apps, "Mystery", move |web| g.set(Some(web)));
    let dialog = ui.apps.web_dialog.borrow().clone().expect("the question");
    assert_eq!(
        dialog.heading().unwrap(),
        "Let the assistant search the web?"
    );
    assert!(dialog.body().contains("may be out of date"));
    dialog.emit_by_name::<()>("response", &[&"decline"]);
    assert_eq!(got.get(), Some(false));
    assert!(!read(dir.join("agents.json")).contains("\"web\": \"always\""));

    let g = got.clone();
    crate::app_page::web_question(&ui.apps, "Mystery", move |web| g.set(Some(web)));
    let dialog = ui.apps.web_dialog.borrow().clone().unwrap();
    dialog.emit_by_name::<()>("response", &[&"always"]);
    assert_eq!(got.get(), Some(true));
    assert!(read(dir.join("agents.json")).contains("\"web\": \"always\""));
    // Saved: not asked again.
    got.set(None);
    let g = got.clone();
    crate::app_page::web_question(&ui.apps, "Mystery", move |web| g.set(Some(web)));
    assert!(ui.apps.web_dialog.borrow().is_none());
    assert_eq!(got.get(), Some(true));
}

#[gtk::test]
fn check_now_installs_only_a_newer_weekly_app() {
    let (ui, _, dir) = window_with_apps_then("deb-weekly", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
        std::fs::create_dir_all(dir.join("latest")).unwrap();
        std::fs::write(dir.join("latest/webex"), "46.10.0.36042").unwrap();
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    let ap = open_installed(&ui, "Webex");
    let row = ap
        .model
        .borrow()
        .as_ref()
        .unwrap()
        .row(gm_core::page::Kind::Deb)
        .cloned()
        .unwrap();
    assert!(matches!(row.deb_check, gm_core::page::DebCheck::Weekly(_)));
    assert!(
        row.details
            .iter()
            .any(|d| d.contains("Checked once a week"))
    );
    find_button(ap.kinds.upcast_ref(), "check-deb-now")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok);
    assert_eq!(
        outcome.message,
        "You already have the latest version of Webex (46.10.0.36042)."
    );
    std::fs::write(dir.join("latest/webex"), "46.11.0.1").unwrap();
    settle("the button again", || {
        find_button(ap.kinds.upcast_ref(), "check-deb-now").is_some()
    });
    find_button(ap.kinds.upcast_ref(), "check-deb-now")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert_eq!(outcome.message, "Webex is updated to version 46.11.0.1.");
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert_eq!(apps.deb("webex").unwrap().version, "46.11.0.1");
}

// ── Settings → Displays (M2), against the stand-in screens ────────────────

fn displays_window(name: &str) -> (Rc<Ui>, Rc<crate::displays_page::DisplaysPage>) {
    let (ui, _, _) = window_with_apps(name, "no-device\n");
    window::show_displays(&ui);
    let page = ui.displays.clone();
    settle("the screens", || page.wanted.borrow().len() == 2);
    (ui, page)
}

fn items(row: &adw::ComboRow) -> Vec<String> {
    let model = row.model().unwrap();
    (0..model.n_items())
        .map(|i| {
            model
                .item(i)
                .and_downcast::<gtk::StringObject>()
                .unwrap()
                .string()
                .to_string()
        })
        .collect()
}

fn pick_item(row: &adw::ComboRow, label: &str) {
    let i = items(row)
        .iter()
        .position(|l| l == label)
        .unwrap_or_else(|| panic!("no {label} in {:?}", items(row)));
    row.set_selected(i as u32);
}

fn lg(page: &crate::displays_page::DisplaysPage) -> gm_core::displays::Screen {
    page.displays
        .as_ref()
        .unwrap()
        .screens()
        .into_iter()
        .find(|s| s.connector == "DP-1")
        .unwrap()
}

/// Answers "Keep these display settings?" as a click would.
fn answer_keep(page: &crate::displays_page::DisplaysPage, response: &str) {
    settle("the question", || page.keep.borrow().is_some());
    let dialog = page.keep.borrow().clone().unwrap();
    dialog.emit_by_name::<()>("response", &[&response]);
    dialog.force_close();
    settle("the answer", || page.keep.borrow().is_none());
}

#[gtk::test]
fn the_displays_page_lists_the_screens() {
    let (ui, page) = displays_window("displays-list");
    assert_eq!(ui.pages.selected_row(), Some(ui.displays_row.clone()));
    assert!(page.arrangement.is_visible());
    assert_eq!(
        items(&page.picker),
        ["Built-in display", "LG Electronics LG ULTRAGEAR"]
    );
    // Left to right as on the desk, the laptop's panel selected first.
    // (The desktop listed the monitor first.)
    let d = page.displays.clone().unwrap();
    let mut flipped = d.screens();
    flipped.reverse();
    d.fake_replace(flipped);
    settle("the reorder", || {
        page.wanted.borrow()[0].connector == "eDP-1"
    });
    assert_eq!(*page.selected.borrow(), "eDP-1");
    assert_eq!(items(&page.resolution)[0], "2256 × 1504 (recommended)");
    assert_eq!(items(&page.scale)[page.scale.selected() as usize], "150 %");
    // Only refresh rate shown for it: one choice.
    assert_eq!(items(&page.refresh), ["60 Hz"]);
    assert!(!page.vrr.is_visible(), "the panel has no VRR");
    // The monitor: its rates, VRR off, mirroring offered.
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    assert_eq!(*page.selected.borrow(), "DP-1");
    assert_eq!(items(&page.refresh), ["143.86 Hz", "59.95 Hz"]);
    assert!(page.vrr.is_visible() && !page.vrr.is_active());
    assert!(page.mirror.is_visible());
    assert_eq!(items(&page.mirror), ["Nothing", "Built-in display"]);
    assert!(!page.apply.is_sensitive(), "nothing changed yet");
}

#[gtk::test]
fn a_dragged_screen_snaps_into_place() {
    let (_ui, page) = displays_window("displays-drag");
    // Dropped with a gap below and to the right of the panel (1504 × 1003
    // at 150 %): it touches the panel's right edge, where it was dropped.
    crate::displays_page::drop_screen(&page, "DP-1", 3000, 500);
    let s = page
        .wanted
        .borrow()
        .iter()
        .find(|s| s.connector == "DP-1")
        .cloned()
        .unwrap();
    assert_eq!((s.x, s.y), (1504, 500));
    assert!(page.apply.is_sensitive());
    // Dropped over the panel: pushed out, never overlapping.
    crate::displays_page::drop_screen(&page, "DP-1", 100, 100);
    assert!(gm_core::displays::layout_ok(&page.wanted.borrow()));
}

#[gtk::test]
fn a_screen_snaps_while_dragged_and_the_picture_keeps_its_size() {
    use crate::displays_page::{begin_drag, drag_screen, drop_screen};
    let (_ui, page) = displays_window("displays-drag-live");
    let dp1 = |page: &crate::displays_page::DisplaysPage| {
        let s = page
            .wanted
            .borrow()
            .iter()
            .find(|s| s.connector == "DP-1")
            .cloned()
            .unwrap();
        (s.x, s.y)
    };
    // Drawn once, fitted: the panel (1504 × 1003) and the monitor to its
    // right (2560 × 1440).
    settle("the arrangement drawn", || page.draws.get() > 0);
    let zoom = page.view.get().0;
    assert!(zoom < 1.0);
    assert!(begin_drag(&page, "DP-1"));
    // Over the panel, then below it: each move is snapped, never
    // overlapping, and drawn at the zoom the drag began with (M2b: it used
    // to be fitted again on every frame, so the screens grew and shrank).
    for (x, y, want) in [(100, 100, None), (200, 1100, Some((200, 1003)))] {
        let drawn = page.draws.get();
        drag_screen(&page, "DP-1", x, y);
        assert!(gm_core::displays::layout_ok(&page.wanted.borrow()));
        if let Some(want) = want {
            assert_eq!(dp1(&page), want);
        }
        settle("the move drawn", || page.draws.get() > drawn);
        assert!((page.view.get().0 - zoom).abs() < 1e-9);
    }
    // The drop lands where it was last drawn, and the picture fits again.
    let drawn = page.draws.get();
    drop_screen(&page, "DP-1", 200, 1003);
    assert_eq!(dp1(&page), (200, 1003));
    settle("the drop drawn", || page.draws.get() > drawn);
    assert!((page.view.get().0 - zoom).abs() > 1e-6);
    assert!(page.apply.is_sensitive());
}

#[gtk::test]
fn apply_asks_and_keep_saves() {
    let (_ui, page) = displays_window("displays-keep");
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    pick_item(&page.scale, "125 %");
    page.apply.emit_clicked();
    // Used straight away, saved only on Keep.
    settle("the question", || page.keep.borrow().is_some());
    assert!((lg(&page).scale - 1.25).abs() < 0.001);
    assert!(!page.paths.monitors_conf.exists());
    answer_keep(&page, "keep");
    settle("saved", || page.paths.monitors_conf.exists());
    let text = std::fs::read_to_string(&page.paths.monitors_conf).unwrap();
    assert!(
        text.contains("monitor_rule=make:LG Electronics,model:LG ULTRAGEAR,serial:123,disable:0,width:2560,height:1440,refresh:143.856,x:1504,y:0,scale:1.25"),
        "{text}"
    );
    assert!(
        text.contains("monitor_rule=make:BOE,model:NE135FBM-N41,"),
        "{text}"
    );
    assert!(page.status.label().starts_with("Saved"));
    assert!(!page.apply.is_sensitive());
}

#[gtk::test]
fn go_back_and_the_timeout_put_the_old_settings_back() {
    let (_ui, page) = displays_window("displays-back");
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    pick_item(&page.rotation, "90°");
    page.apply.emit_clicked();
    settle("the question", || page.keep.borrow().is_some());
    assert_eq!(lg(&page).transform, 1);
    answer_keep(&page, "back");
    settle("went back", || lg(&page).transform == 0);
    assert!(!page.paths.monitors_conf.exists(), "nothing saved");
    // Nobody answers: it goes back by itself.
    page.keep_seconds.set(1);
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    pick_item(&page.resolution, "1920 × 1080");
    page.apply.emit_clicked();
    settle("the question", || page.keep.borrow().is_some());
    assert_eq!(lg(&page).current, Some((1920, 1080, 60000)));
    settle("the timeout", || page.keep.borrow().is_none());
    settle("went back", || {
        lg(&page).current == Some((2560, 1440, 143_856))
    });
    assert!(!page.paths.monitors_conf.exists(), "nothing saved");
    assert!(page.status.label().starts_with("Went back"));
}

#[gtk::test]
fn a_layout_the_desktop_refuses_is_not_used() {
    let (_ui, page) = displays_window("displays-refused");
    page.displays.as_ref().unwrap().set_fake_refuse(true);
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    page.vrr.set_active(true);
    page.apply.emit_clicked();
    settle("the answer", || !page.status.label().is_empty());
    assert_eq!(
        page.status.label(),
        "These screens can't use those settings together."
    );
    assert!(page.keep.borrow().is_none());
    assert!(!lg(&page).vrr);
    assert!(
        page.apply.is_sensitive(),
        "the change is still there to try again"
    );
}

#[gtk::test]
fn the_last_screen_stays_on_and_one_screen_has_no_arrangement() {
    let (_ui, page) = displays_window("displays-last");
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    page.on.set_active(false);
    pick_item(&page.picker, "Built-in display");
    assert!(page.on.is_active());
    assert!(!page.on.is_sensitive(), "the only screen that's on");
    assert_eq!(
        page.on.subtitle().as_deref(),
        Some("The only screen that's on")
    );
    // The monitor unplugged (DS8): one screen, no arrangement.
    let d = page.displays.clone().unwrap();
    let only = d.screens().into_iter().filter(|s| s.is_builtin()).collect();
    d.fake_replace(only);
    settle("the unplug", || page.wanted.borrow().len() == 1);
    assert!(!page.arrangement.is_visible());
    assert!(!page.picker.is_visible());
    assert!(!page.mirror.is_visible());
    assert_eq!(
        page.status.label(),
        "The screens changed, so your changes were undone."
    );
}

#[gtk::test]
fn mirroring_is_saved_as_its_picked() {
    let (_ui, page) = displays_window("displays-mirror");
    pick_item(&page.picker, "Built-in display");
    pick_item(&page.mirror, "LG Electronics LG ULTRAGEAR");
    assert_eq!(
        gm_system::displays::mirror(&page.paths),
        Some(gm_core::displays::Mirror {
            source: "eDP-1".into(),
            target: "DP-1".into(),
        })
    );
    assert_eq!(page.status.label(), "Mirroring is on.");
    pick_item(&page.mirror, "Nothing");
    assert_eq!(gm_system::displays::mirror(&page.paths), None);
}

#[gtk::test]
fn a_custom_resolution_is_added_used_kept_and_removed() {
    use crate::displays_page::{add_custom, remove_custom};
    let (_ui, page) = displays_window("displays-custom");
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    assert!(page.more.is_visible());
    // The dialog: Add stays off until the fields hold something addable.
    page.custom_add.emit_clicked();
    let dialog = page.custom_dialog.borrow().clone().expect("the dialog");
    assert!(!dialog.is_response_enabled("add"));
    dialog.emit_by_name::<()>("response", &[&"cancel"]);
    dialog.force_close();
    assert!(page.custom_dialog.borrow().is_none());

    // Kyle's laptop size, for the monitor only.
    add_custom(&page, "2256", "1504", "60").unwrap();
    assert!(
        items(&page.resolution).contains(&"2256 × 1504 (custom)".to_string()),
        "{:?}",
        items(&page.resolution)
    );
    assert_eq!(
        page.status.label(),
        "Added 2256 × 1504 at 60 Hz. Pick it under Resolution, then Apply."
    );
    assert_eq!(page.custom_rows.borrow().len(), 1);
    let saved = gm_system::displays::custom_resolutions(&page.paths);
    assert_eq!(saved.resolutions.len(), 1);
    assert_eq!(saved.resolutions[0].model, "LG ULTRAGEAR");
    assert_eq!(
        add_custom(&page, "2256", "1504", "60"),
        Err("That resolution is already added.".to_string())
    );
    assert_eq!(
        add_custom(&page, "1920", "1080", "60"),
        Err("This screen already offers that resolution.".to_string())
    );
    assert_eq!(
        add_custom(&page, "2256", "", "60"),
        Err("The height must be a whole number from 200 to 8640.".to_string())
    );
    pick_item(&page.picker, "Built-in display");
    assert!(
        !items(&page.resolution)
            .iter()
            .any(|l| l.starts_with("2256 × 1504 (custom)")),
        "the panel doesn't get the monitor's"
    );
    assert!(page.custom_rows.borrow().is_empty());

    // Picked, applied and kept: the saved rule asks Mango for it.
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    pick_item(&page.resolution, "2256 × 1504 (custom)");
    assert_eq!(items(&page.refresh), ["60 Hz"]);
    page.apply.emit_clicked();
    answer_keep(&page, "keep");
    assert_eq!(lg(&page).current, Some((2256, 1504, 60000)));
    let conf = std::fs::read_to_string(&page.paths.monitors_conf).unwrap();
    assert!(
        conf.contains("width:2256,height:1504,refresh:60.000"),
        "{conf}"
    );
    pick_item(&page.picker, "LG Electronics LG ULTRAGEAR");
    assert_eq!(
        items(&page.resolution)[page.resolution.selected() as usize],
        "2256 × 1504 (custom)"
    );

    // Removed: off the list and the file.
    let c = page.custom_rows.borrow()[0].0.clone();
    remove_custom(&page, &c);
    assert!(page.custom_rows.borrow().is_empty());
    assert!(
        gm_system::displays::custom_resolutions(&page.paths)
            .resolutions
            .is_empty()
    );
    assert_eq!(page.status.label(), "Removed 2256 × 1504 at 60 Hz.");

    // One picked but not applied, then removed: back to the recommended.
    add_custom(&page, "1920", "1200", "60").unwrap();
    pick_item(&page.resolution, "1920 × 1200 (custom)");
    let c = page.custom_rows.borrow()[0].0.clone();
    remove_custom(&page, &c);
    let want = page
        .wanted
        .borrow()
        .iter()
        .find(|s| s.connector == "DP-1")
        .unwrap()
        .current;
    assert_eq!(want, Some((2560, 1440, 143_856)));
    assert!(
        !items(&page.resolution)
            .iter()
            .any(|l| l.starts_with("1920 × 1200"))
    );
}

#[gtk::test]
fn a_desktop_without_output_management_says_so() {
    let page = crate::displays_page::build(crate::displays_page::Source::Unsupported);
    let status = page.root.clone().downcast::<adw::StatusPage>().unwrap();
    assert_eq!(
        status.title(),
        "Gimbal can't change displays on this desktop"
    );
}

// H1: Settings → History.

/// Three systems (1 unrecorded, 2 and 3 recorded), the third in use and
/// started normally; the stand-in's boot id is "boot-a".
fn history_fixture(dir: &std::path::Path) {
    use std::os::unix::fs::symlink;
    std::fs::create_dir_all(dir.join("profiles")).unwrap();
    std::fs::create_dir_all(dir.join("kernels")).unwrap();
    for k in ["k1", "k1-initrd", "k2", "k2-initrd"] {
        std::fs::write(dir.join("kernels").join(k), "").unwrap();
    }
    for (n, kernel) in [(1, "k1"), (2, "k1"), (3, "k1")] {
        let sys = dir.join(format!("systems/s{n}"));
        std::fs::create_dir_all(&sys).unwrap();
        symlink(dir.join("kernels").join(kernel), sys.join("kernel")).unwrap();
        symlink(
            dir.join("kernels").join(format!("{kernel}-initrd")),
            sys.join("initrd"),
        )
        .unwrap();
        symlink(&sys, dir.join(format!("profiles/system-{n}-link"))).unwrap();
    }
    symlink("system-3-link", dir.join("profiles/system")).unwrap();
    symlink(dir.join("systems/s3"), dir.join("booted")).unwrap();
    symlink(dir.join("systems/s3"), dir.join("current")).unwrap();
    std::fs::write(dir.join("boot_id"), "boot-a\n").unwrap();
    for (n, what) in [
        (2, "Installed Zoom, version 6.2."),
        (3, "Installed hello, version 2.12, from NixOS."),
    ] {
        let r = gm_core::generations::Record {
            version: 1,
            generation: n,
            time: 1_796_500_000 + i64::from(n) * 3600,
            system: dir.join(format!("systems/s{n}")).display().to_string(),
            what: vec![what.into()],
            files_known: true,
            files: vec!["apps.json".into()],
            ..Default::default()
        };
        let rd = dir.join(format!("generations/{n}"));
        std::fs::create_dir_all(&rd).unwrap();
        std::fs::write(rd.join("record.json"), r.to_json()).unwrap();
    }
}

fn history_window(name: &str, setup: impl FnOnce(&std::path::Path)) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps_then(name, "no-device\n", |dir| {
        history_fixture(dir);
        setup(dir);
    });
    window::show_history(&ui);
    crate::history_page::refresh(&ui.history);
    (ui, dir)
}

fn answer(page: &crate::history_page::HistoryPage, response: &str) -> (String, String) {
    settle("the question", || page.dialog.borrow().is_some());
    let dialog = page.dialog.borrow().clone().unwrap();
    let text = (
        dialog.heading().unwrap_or_default().to_string(),
        dialog.body().to_string(),
    );
    dialog.emit_by_name::<()>("response", &[&response]);
    dialog.force_close();
    text
}

fn went_back(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("went-back.log")).unwrap_or_default()
}

fn names_under(w: &gtk::Widget, out: &mut Vec<String>) {
    out.push(w.widget_name().to_string());
    let mut child = w.first_child();
    while let Some(c) = child {
        names_under(&c, out);
        child = c.next_sibling();
    }
}

// M55: systems marked as known good.

/// Marks system `n` of the stand-in, as gimbald's profiles do.
fn mark_fixture(dir: &std::path::Path, n: u32) {
    let o = crate::known_good::fake_mark(dir, n, "", true, None);
    assert!(o.ok, "{}", o.message);
}

/// The weekly cleanup removed system `n`'s own link.
fn clean_fixture(dir: &std::path::Path, n: u32) {
    std::fs::remove_file(dir.join(format!("profiles/system-{n}-link"))).unwrap();
}

/// Three more systems, 4 to 6, the last in use and started normally.
fn more_systems(dir: &std::path::Path) {
    use std::os::unix::fs::symlink;
    for n in 4..=6 {
        let sys = dir.join(format!("systems/s{n}"));
        std::fs::create_dir_all(&sys).unwrap();
        for (part, file) in [("kernel", "k1"), ("initrd", "k1-initrd")] {
            symlink(dir.join("kernels").join(file), sys.join(part)).unwrap();
        }
        symlink(&sys, dir.join(format!("profiles/system-{n}-link"))).unwrap();
    }
    for (link, to) in [
        ("profiles/system", std::path::PathBuf::from("system-6-link")),
        ("booted", dir.join("systems/s6")),
        ("current", dir.join("systems/s6")),
    ] {
        std::fs::remove_file(dir.join(link)).unwrap();
        symlink(to, dir.join(link)).unwrap();
    }
}

fn marked_numbers(dir: &std::path::Path) -> Vec<u32> {
    gm_core::generations::marks(&dir.join("profiles/system"))
        .iter()
        .map(|m| m.number)
        .collect()
}

/// Answers "Update Gimbal OS?", with the mark or without: its heading, its
/// body and the mark's words.
fn answer_update(ui: &Ui, mark: bool, response: &str) -> (String, String, String) {
    settle("the question", || {
        ui.apps.update_question.borrow().is_some()
    });
    let q = ui.apps.update_question.borrow().clone().unwrap();
    let text = (
        q.dialog.heading().unwrap_or_default().to_string(),
        q.dialog.body().to_string(),
        format!(
            "{}\n{}",
            q.row.title(),
            q.row.subtitle().unwrap_or_default()
        ),
    );
    if let Some(c) = &q.check {
        assert!(!c.is_active(), "off every time");
        c.set_active(mark);
    } else {
        assert!(!mark, "nothing to check: {}", text.2);
    }
    q.dialog.emit_by_name::<()>("response", &[&response]);
    q.dialog.force_close();
    text
}

fn update_window(name: &str, setup: impl FnOnce(&std::path::Path)) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps_then(name, "no-device\n", |dir| {
        system_fixture(dir, NEW_REV);
        history_fixture(dir);
        setup(dir);
    });
    system_lines(&ui);
    (ui, dir)
}

#[gtk::test]
fn update_now_offers_to_mark_the_system_you_have_first() {
    let (ui, dir) = update_window("good-update", |_| {});
    // Cancel changes nothing, checked or not.
    ui.apps.system.update.emit_clicked();
    let (heading, body, words) = answer_update(&ui, true, "cancel");
    assert_eq!(heading, "Update Gimbal OS?");
    assert_eq!(body, "");
    assert_eq!(
        words,
        "Mark the system you have now as known good first\nIt stays in History and the boot menu until you remove the mark."
    );
    spin();
    assert!(ui.apps.last_outcome.borrow().is_none());
    assert!(marked_numbers(&dir).is_empty());
    // The mark, then the update, in one go.
    ui.apps.system.update.emit_clicked();
    answer_update(&ui, true, "update");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(marked_numbers(&dir), vec![3]);
    assert!(read(dir.join("flake.lock")).contains(NEW_REV));
}

#[gtk::test]
fn an_update_whose_mark_failed_doesnt_start() {
    let (ui, dir) = update_window("good-update-fails", |dir| {
        std::fs::write(dir.join("known-good-fails"), "").unwrap();
    });
    ui.apps.system.update.emit_clicked();
    answer_update(&ui, true, "update");
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    assert!(
        outcome
            .message
            .starts_with("The boot menu couldn't be updated")
            && outcome.message.ends_with(" Gimbal OS wasn't updated."),
        "{}",
        outcome.message
    );
    assert!(read(dir.join("flake.lock")).contains(OLD_REV));
    assert!(marked_numbers(&dir).is_empty());
}

#[gtk::test]
fn a_marked_system_isnt_offered_again() {
    let (ui, dir) = update_window("good-update-already", |dir| mark_fixture(dir, 3));
    ui.apps.system.update.emit_clicked();
    let (_, _, words) = answer_update(&ui, false, "update");
    assert_eq!(words, "The system you have now is marked as known good\n");
    assert!(finish(&ui).ok);
    assert_eq!(marked_numbers(&dir), vec![3]);
}

#[gtk::test]
fn before_the_restart_the_offer_is_for_the_system_that_was_started() {
    let (ui, dir) = update_window("good-update-restart", |dir| {
        // 3 has another Linux; the computer still runs the one 2 started.
        let s3 = dir.join("systems/s3");
        std::fs::remove_file(s3.join("kernel")).unwrap();
        std::os::unix::fs::symlink(dir.join("kernels/k2"), s3.join("kernel")).unwrap();
        std::fs::remove_file(dir.join("booted")).unwrap();
        std::os::unix::fs::symlink(dir.join("systems/s2"), dir.join("booted")).unwrap();
        // And there are three marks already.
        for n in [7, 8, 9] {
            std::fs::create_dir_all(dir.join(format!("systems/s{n}"))).unwrap();
            let link = dir.join(format!("profiles/system-{n}-link"));
            std::os::unix::fs::symlink(dir.join(format!("systems/s{n}")), &link).unwrap();
            mark_fixture(dir, n);
        }
        clean_fixture(dir, 7);
    });
    ui.apps.system.update.emit_clicked();
    let (_, _, words) = answer_update(&ui, true, "update");
    let words = words.lines().nth(1).unwrap();
    assert!(
        words.starts_with(
            "You haven't restarted since the last update, so this marks the system from "
        ),
        "{words}"
    );
    assert!(
        words.contains(", the one you've been running. It stays in History")
            && words.contains(" Three are marked already, so the oldest, from ")
            && words.ends_with(", loses its mark and is no longer kept."),
        "{words}"
    );
    assert!(finish(&ui).ok);
    assert_eq!(marked_numbers(&dir), vec![2, 8, 9]);
}

#[gtk::test]
fn the_star_marks_a_system_and_takes_the_mark_away() {
    let (ui, dir) = history_window("good-star", more_systems);
    let page = ui.history.clone();
    crate::history_page::show_earlier(&page);
    let shown = page.nav.visible_page().unwrap();
    let star = |n: u32| find_button(shown.upcast_ref(), &format!("history-good-{n}"));
    let known_good = || {
        shown_text(shown.upcast_ref())
            .lines()
            .filter(|l| l.ends_with(" · Known good"))
            .count()
    };
    let says = |b: &gtk::Button| {
        (
            b.icon_name().unwrap_or_default().to_string(),
            b.tooltip_text().unwrap_or_default().to_string(),
        )
    };
    let off = ("non-starred-symbolic".into(), "Mark as known good".into());
    let on = (
        "starred-symbolic".into(),
        "Remove the mark as known good".into(),
    );
    // Every system can be marked, the one in use too.
    let six = star(6).unwrap();
    assert_eq!(says(&six), off);
    assert_eq!(known_good(), 0);
    six.emit_clicked();
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert!(page.dialog.borrow().is_none(), "nothing to ask");
    assert!(page.status.label().starts_with("Marked the system from "));
    assert_eq!(marked_numbers(&dir), vec![6]);
    // The open list says so, and it's the same list: it doesn't jump.
    assert_eq!(says(&six), on);
    assert_eq!(star(6).unwrap(), six);
    assert_eq!(known_good(), 1);
    // Off again without asking: its own link still keeps it.
    six.emit_clicked();
    assert!(finish(&ui).ok);
    assert!(marked_numbers(&dir).is_empty());
    assert_eq!(says(&six), off);

    // Three marks, and 2 is only kept by its own.
    for n in [2, 4, 5] {
        mark_fixture(&dir, n);
    }
    clean_fixture(&dir, 2);
    crate::history_page::refresh(&page);
    assert_eq!(known_good(), 3);
    assert_eq!(says(&star(2).unwrap()), on);
    // A fourth names the one that gives way.
    star(6).unwrap().emit_clicked();
    let (heading, body) = answer(&page, "cancel");
    assert!(
        heading.starts_with("Mark the system from ") && heading.ends_with(" as known good?"),
        "{heading}"
    );
    assert!(
        body.ends_with(", loses its mark and is no longer kept."),
        "{body}"
    );
    assert_eq!(marked_numbers(&dir), vec![2, 4, 5]);
    star(6).unwrap().emit_clicked();
    answer(&page, "yes");
    assert!(finish(&ui).ok);
    assert_eq!(marked_numbers(&dir), vec![4, 5, 6]);
    assert!(star(2).is_none(), "its row went with it");

    // One that only its mark keeps: asked before it's gone.
    clean_fixture(&dir, 4);
    crate::history_page::refresh(&page);
    star(4).unwrap().emit_clicked();
    let (heading, body) = answer(&page, "cancel");
    assert_eq!(heading, "Remove the mark?");
    assert!(
        body.contains("gone from History and the boot menu"),
        "{body}"
    );
    assert!(star(4).is_some());
    star(4).unwrap().emit_clicked();
    answer(&page, "yes");
    assert!(finish(&ui).ok);
    assert!(star(4).is_none());
    assert_eq!(marked_numbers(&dir), vec![5, 6]);
    // Going back to a marked system is a normal go back.
    find_button(shown.upcast_ref(), "history-go-back-5")
        .unwrap()
        .emit_clicked();
    answer(&page, "go-back");
    assert!(finish(&ui).ok);
    assert_eq!(went_back(&dir).trim(), "5");
}

#[gtk::test]
fn history_goes_back_to_the_previous_system_after_asking() {
    let (ui, dir) = history_window("history-previous", |_| {});
    let page = ui.history.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.history_row.clone()));
    assert!(!page.boot_group.is_visible(), "started normally");
    let subtitle = page.previous_row.subtitle().unwrap_or_default().to_string();
    assert!(
        subtitle.ends_with(": Installed Zoom, version 6.2."),
        "{subtitle}"
    );
    assert!(page.go_back.is_sensitive());
    // Cancel changes nothing.
    page.go_back.emit_clicked();
    answer(&page, "cancel");
    assert_eq!(went_back(&dir), "");
    page.go_back.emit_clicked();
    let (heading, body) = answer(&page, "go-back");
    assert!(
        heading.starts_with("Go back to the system from "),
        "{heading}"
    );
    assert_eq!(
        body,
        "This undoes:\n• Installed hello, version 2.12, from NixOS."
    );
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(went_back(&dir).trim(), "2");
    assert!(
        page.status
            .label()
            .starts_with("Went back to the system from ")
    );
    // Nothing about going back anywhere in the Library (Kyle: separate).
    let mut names = Vec::new();
    names_under(ui.apps.library_nav.upcast_ref(), &mut names);
    assert!(
        !names.iter().any(|n| n.starts_with("history-")),
        "{names:?}"
    );
    assert_eq!(
        find_button(ui.apps.library_nav.upcast_ref(), "history-go-back"),
        None
    );
}

#[gtk::test]
fn a_history_page_has_no_second_set_of_window_buttons() {
    let (ui, _dir) = history_window("history-buttons", |_| {});
    crate::history_page::show_earlier(&ui.history);
    let shown = ui.history.nav.visible_page().unwrap();
    assert_eq!(shown.tag().as_deref(), Some("history-earlier"));
    assert_one_set_of_window_buttons(&ui, "Settings → History → Earlier systems");
}

#[gtk::test]
fn earlier_systems_list_every_generation_and_warn_about_unrecorded_ones() {
    let (ui, dir) = history_window("history-earlier", |_| {});
    let page = ui.history.clone();
    crate::history_page::show_earlier(&page);
    let shown = page.nav.visible_page().unwrap();
    assert_eq!(shown.tag().as_deref(), Some("history-earlier"));
    let text = shown_text(shown.upcast_ref());
    assert!(text.contains("In use"), "{text}");
    assert!(text.contains("Not recorded"), "{text}");
    assert!(text.contains("Installed Zoom"), "{text}");
    // The one in use has no Go back button; the others do.
    assert!(find_button(shown.upcast_ref(), "history-go-back-3").is_none());
    assert!(find_button(shown.upcast_ref(), "history-go-back-2").is_some());
    find_button(shown.upcast_ref(), "history-go-back-1")
        .unwrap()
        .emit_clicked();
    let (_, body) = answer(&page, "go-back");
    assert!(
        body.contains("doesn't know which apps and version files this system had"),
        "{body}"
    );
    assert!(
        body.starts_with("This undoes:\n• Installed hello"),
        "{body}"
    );
    let outcome = finish(&ui);
    assert!(outcome.ok);
    assert_eq!(went_back(&dir).trim(), "1");
}

#[gtk::test]
fn a_system_started_from_the_boot_menu_can_be_kept() {
    let (ui, dir) = history_window("history-boot", |dir| {
        for link in ["booted", "current"] {
            std::fs::remove_file(dir.join(link)).unwrap();
            std::os::unix::fs::symlink(dir.join("systems/s2"), dir.join(link)).unwrap();
        }
    });
    let page = ui.history.clone();
    assert!(page.boot_row.is_visible());
    assert!(
        page.boot_row
            .title()
            .starts_with("You started an older system from the boot menu (")
    );
    assert!(!page.restart_row.is_visible());
    // Not now: hidden for this boot only.
    page.not_now.emit_clicked();
    assert!(!page.boot_row.is_visible());
    crate::history_page::refresh(&page);
    assert!(!page.boot_row.is_visible());
    std::fs::write(dir.join("boot_id"), "boot-b\n").unwrap();
    crate::history_page::refresh(&page);
    assert!(page.boot_row.is_visible());
    page.keep.emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok);
    assert_eq!(went_back(&dir).trim(), "2");
}

#[gtk::test]
fn a_different_linux_asks_for_a_restart() {
    let (ui, dir) = history_window("history-restart", |dir| {
        // The system in use (3) now has kernel k2; the computer runs 2's k1.
        let s3 = dir.join("systems/s3");
        std::fs::remove_file(s3.join("kernel")).unwrap();
        std::os::unix::fs::symlink(dir.join("kernels/k2"), s3.join("kernel")).unwrap();
        std::fs::remove_file(dir.join("booted")).unwrap();
        std::os::unix::fs::symlink(dir.join("systems/s2"), dir.join("booted")).unwrap();
    });
    let page = ui.history.clone();
    assert!(page.restart_row.is_visible());
    assert!(
        !page.boot_row.is_visible(),
        "something switched since the start"
    );
    page.restart.emit_clicked();
    assert!(dir.join("restarted").exists());
}

/// A history repo like gimbald's: two saved changes.
fn history_repo(dir: &std::path::Path) {
    let work = dir.join("history-work");
    std::fs::create_dir_all(&work).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("--git-dir")
            .arg(dir.join("history.git"))
            .arg("--work-tree")
            .arg(&work)
            .args([
                "-c",
                "user.name=Gimbal",
                "-c",
                "user.email=gimbal@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            ok.status.success(),
            "{}",
            String::from_utf8_lossy(&ok.stderr)
        );
    };
    let init = std::process::Command::new("git")
        .args(["init", "-q", "--bare"])
        .arg(dir.join("history.git"))
        .status()
        .unwrap();
    assert!(init.success());
    std::fs::write(work.join("apps.json"), "{\n  \"old\": 1\n}\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "History turned on"]);
    std::fs::write(work.join("apps.json"), "{\n  \"new\": 2\n}\n").unwrap();
    git(&["add", "-A"]);
    git(&[
        "commit",
        "-q",
        "-m",
        "Installed hello, version 2.12, from NixOS.\n\nAsked by kyle.",
    ]);
}

#[gtk::test]
fn the_history_lists_changes_shows_diffs_and_turns_off_and_deletes() {
    let (ui, dir) = history_window("history-repo", |dir| {
        history_repo(dir);
        std::fs::write(dir.join("history-on"), "").unwrap();
    });
    let page = ui.history.clone();
    assert!(page.switch.is_active());
    assert!(!page.saved_row.is_visible(), "Delete only while off");
    let titles: Vec<String> = page
        .commit_rows
        .borrow()
        .iter()
        .map(|r| r.title().to_string())
        .collect();
    assert_eq!(
        titles,
        vec![
            "Installed hello, version 2.12, from NixOS.",
            "History turned on"
        ]
    );
    page.commit_rows.borrow()[0].emit_by_name::<()>("activated", &[]);
    let shown = page.nav.visible_page().unwrap();
    assert_eq!(shown.tag().as_deref(), Some("history-diff"));
    let mut names = Vec::new();
    names_under(shown.upcast_ref(), &mut names);
    assert!(names.iter().any(|n| n == "history-diff"));
    let diff = crate::history_page::diff(
        &page.paths,
        &crate::history_page::commits(&page.paths)[0].id,
    );
    assert!(diff.contains("+  \"new\": 2"), "{diff}");
    assert!(diff.contains("-  \"old\": 1"), "{diff}");
    page.nav.pop();
    // Off: saved changes kept, Delete offered.
    page.switch.set_active(false);
    let outcome = finish(&ui);
    assert!(outcome.ok);
    assert!(!dir.join("history-on").exists());
    assert!(!page.switch.is_active());
    assert!(page.saved_row.is_visible());
    assert_eq!(
        page.saved_row.subtitle().as_deref(),
        Some("2 saved changes")
    );
    assert_eq!(page.commit_rows.borrow().len(), 2, "still readable");
    page.delete.emit_clicked();
    let (_, body) = answer(&page, "delete");
    assert_eq!(body, "This deletes 2 saved changes. It can't be undone.");
    let outcome = finish(&ui);
    assert!(outcome.ok);
    assert!(!dir.join("history.git").exists());
    assert!(!page.saved_row.is_visible());
    assert!(page.commit_rows.borrow().is_empty());
    // On again.
    page.switch.set_active(true);
    let outcome = finish(&ui);
    assert!(outcome.ok);
    assert!(dir.join("history-on").exists());
}

#[gtk::test]
fn check_boot_notifies_once_per_boot_and_only_for_an_older_system() {
    let (_ui, dir) = history_window("history-check-boot", |_| {});
    let source = crate::apps_page::Source::Fake(dir.clone());
    crate::history_page::check_boot(&source);
    assert!(!dir.join("notification").exists(), "started normally");
    for link in ["booted", "current"] {
        std::fs::remove_file(dir.join(link)).unwrap();
        std::os::unix::fs::symlink(dir.join("systems/s2"), dir.join(link)).unwrap();
    }
    crate::history_page::check_boot(&source);
    let text = std::fs::read_to_string(dir.join("notification")).unwrap();
    assert!(
        text.starts_with("You started an older system\nThis computer is running the system from "),
        "{text}"
    );
    std::fs::remove_file(dir.join("notification")).unwrap();
    crate::history_page::check_boot(&source);
    assert!(!dir.join("notification").exists(), "once per boot");
    std::fs::write(dir.join("boot_id"), "boot-b\n").unwrap();
    crate::history_page::check_boot(&source);
    assert!(dir.join("notification").exists(), "the next boot");
    // One marked as known good says so (M55).
    mark_fixture(&dir, 2);
    std::fs::write(dir.join("boot_id"), "boot-c\n").unwrap();
    crate::history_page::check_boot(&source);
    let text = std::fs::read_to_string(dir.join("notification")).unwrap();
    assert!(
        text.contains("running the system you marked as known good, from "),
        "{text}"
    );
}

// M3: Settings → Drives.

fn drives_fixture(dir: &std::path::Path) {
    use gm_core::drives::Part;
    let p = |object: &str, uuid: &str, fs: &str, label: &str, mounts: &[&str], drive: &str| Part {
        object: object.into(),
        device: format!("/dev/{object}"),
        uuid: uuid.into(),
        fs_type: fs.into(),
        usage: match fs {
            "crypto_LUKS" | "BitLocker" => "crypto".into(),
            "swap" => "other".into(),
            _ => "filesystem".into(),
        },
        label: label.into(),
        size: 500_000_000_000,
        mount_points: mounts.iter().map(|s| s.to_string()).collect(),
        drive: drive.into(),
        drive_name: match drive {
            "d1" => "Samsung 980 PRO".into(),
            _ => "SanDisk USB".into(),
        },
        ..Part::default()
    };
    let parts = vec![
        p("sys", "SYS-1", "btrfs", "gimbal", &["/", "/home"], "d1"),
        p("data", "DATA-1111", "ext4", "Data", &[], "d1"),
        p(
            "vault",
            "5f3c2a10-1111-2222-3333-444455556666",
            "crypto_LUKS",
            "",
            &[],
            "d1",
        ),
        p("bitl", "BITL-1", "BitLocker", "", &[], "d1"),
        p(
            "theirs",
            "THEIRS-1",
            "btrfs",
            "Storage",
            &["/mnt/nvme-storage"],
            "d1",
        ),
        Part {
            removable: true,
            ..p(
                "stick",
                "1A2B-3C4D",
                "exfat",
                "STICK",
                &["/run/media/kyle/STICK"],
                "d2",
            )
        },
    ];
    std::fs::write(
        dir.join("udisks.json"),
        serde_json::to_string(&parts).unwrap(),
    )
    .unwrap();
}

fn drives_window(name: &str, setup: impl FnOnce(&std::path::Path)) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps_then(name, "no-device\n", |dir| {
        drives_fixture(dir);
        setup(dir);
    });
    window::show_drives(&ui);
    crate::drives_page::refresh(&ui.drives);
    let page = ui.drives.clone();
    settle("the drives", || !page.parts.borrow().is_empty());
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
    (ui, dir)
}

fn drive_row(page: &crate::drives_page::DrivesPage, uuid: &str) -> adw::ActionRow {
    let mut all = Vec::new();
    all_widgets(page.prefs.upcast_ref(), &mut all);
    all.into_iter()
        .find(|w| w.widget_name() == format!("drive-{uuid}"))
        .and_then(|w| w.downcast().ok())
        .unwrap_or_else(|| panic!("no row for {uuid}"))
}

fn open_drive(
    page: &Rc<crate::drives_page::DrivesPage>,
    uuid: &str,
) -> Rc<crate::drives_page::DriveForm> {
    drive_row(page, uuid).emit_by_name::<()>("activated", &[]);
    page.form.borrow().clone().unwrap()
}

fn after_refresh(page: &crate::drives_page::DrivesPage) {
    for _ in 0..30 {
        glib::MainContext::default().iteration(false);
    }
    let _ = page;
}

fn udisks_log(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("udisks.log")).unwrap_or_default()
}

fn saved_drives(dir: &std::path::Path) -> gm_core::drives::DrivesFile {
    gm_core::drives::DrivesFile::parse(
        std::fs::read_to_string(dir.join("drives.json"))
            .ok()
            .as_deref(),
    )
    .unwrap()
}

#[gtk::test]
fn drives_lists_disks_without_the_system_and_mounts_one_at_start() {
    let (ui, dir) = drives_window("drives-list", |_| {});
    let page = ui.drives.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.drives_row.clone()));
    let titles: Vec<String> = page
        .groups
        .borrow()
        .iter()
        .map(|g| g.title().to_string())
        .collect();
    assert_eq!(titles, vec!["Samsung 980 PRO", "SanDisk USB"]);
    let mut names = Vec::new();
    all_widgets(page.prefs.upcast_ref(), &mut names);
    assert!(
        !names.iter().any(|w| w.widget_name() == "drive-SYS-1"),
        "the system is left out"
    );
    assert_eq!(
        drive_row(&page, "DATA-1111").subtitle().as_deref(),
        Some("500 GB, Linux (ext4). Opens when you click it in Files")
    );
    let f = open_drive(&page, "DATA-1111");
    assert!(!f.at_start.is_active());
    assert_eq!(f.folder.text(), "/mnt/Data");
    assert!(!f.folder.is_sensitive());
    assert!(!f.password.is_visible());
    f.at_start.set_active(true);
    assert!(f.folder.is_sensitive());
    f.apply.emit_clicked();
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    after_refresh(&page);
    let saved = saved_drives(&dir);
    assert_eq!(
        saved.get("DATA-1111").map(|d| d.mount_point.as_str()),
        Some("/mnt/Data")
    );
    settle("the redraw", || {
        f.note.label() == "Data is at /mnt/Data, now and every time the computer starts."
    });
    assert!(
        drive_row(&page, "DATA-1111")
            .subtitle()
            .unwrap()
            .ends_with("Mounted at start: /mnt/Data")
    );
    // Off again.
    f.at_start.set_active(false);
    f.apply.emit_clicked();
    let o = finish(&ui);
    assert!(o.ok);
    assert!(saved_drives(&dir).drives.is_empty());
    // Disks is one button away.
    page.nav.pop();
    find_button(page.prefs.upcast_ref(), "drives-open-disks")
        .unwrap()
        .emit_clicked();
    assert!(udisks_log(&dir).contains("open gnome-disks"));
}

/// M32 (SW3): the window's own header is the only header bar with the
/// window's buttons. A pushed page's header sits under it, so one that keeps
/// its buttons shows a second row of minimize, maximize and close. Headers
/// inside dialogs keep theirs (a dialog's close button is its own).
fn assert_one_set_of_window_buttons(ui: &Ui, place: &str) {
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
    let mut all = Vec::new();
    all_widgets(ui.window.upcast_ref(), &mut all);
    let with_buttons: Vec<adw::HeaderBar> = all
        .into_iter()
        .filter_map(|w| w.downcast::<adw::HeaderBar>().ok())
        .filter(|h| h.ancestor(adw::Dialog::static_type()).is_none())
        .filter(|h| h.shows_start_title_buttons() || h.shows_end_title_buttons())
        .collect();
    let titles: Vec<String> = with_buttons
        .iter()
        .map(|h| {
            h.ancestor(adw::NavigationPage::static_type())
                .and_downcast::<adw::NavigationPage>()
                .map(|p| p.title().to_string())
                .unwrap_or_else(|| "the window".into())
        })
        .collect();
    assert_eq!(
        with_buttons.len(),
        1,
        "{place}: header bars with the window's buttons: {titles:?}"
    );
    assert_eq!(titles, vec!["the window"], "{place}");
}

#[gtk::test]
fn a_drive_page_has_no_second_set_of_window_buttons() {
    let (ui, _dir) = drives_window("drives-buttons", |_| {});
    let page = ui.drives.clone();
    open_drive(&page, "THEIRS-1");
    let shown = page.nav.visible_page().unwrap();
    assert_eq!(shown.tag().as_deref(), Some("drives-drive"));
    assert_one_set_of_window_buttons(&ui, "Settings → Drives → a drive");
}

#[gtk::test]
fn a_drive_open_in_files_is_closed_first_and_a_bad_folder_is_refused() {
    let (ui, dir) = drives_window("drives-stick", |_| {});
    let page = ui.drives.clone();
    let f = open_drive(&page, "1A2B-3C4D");
    assert!(
        f.note.label().contains("can be unplugged"),
        "{}",
        f.note.label()
    );
    f.at_start.set_active(true);
    f.folder.set_text("/etc/stick");
    f.apply.emit_clicked();
    after_refresh(&page);
    assert!(
        f.note.label().contains("Choose a folder"),
        "{}",
        f.note.label()
    );
    assert!(ui.apps.last_outcome.borrow().is_none(), "no job");
    f.folder.set_text("/home/kyle/Stick");
    f.folder
        .set_text(&format!("{}/Stick", glib::home_dir().display()));
    f.apply.emit_clicked();
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert!(udisks_log(&dir).contains("unmount 1A2B-3C4D"));
}

#[gtk::test]
fn an_encrypted_drive_asks_its_password_once_and_clears_it() {
    let (ui, dir) = drives_window("drives-luks", |_| {});
    let page = ui.drives.clone();
    let uuid = "5f3c2a10-1111-2222-3333-444455556666";
    let f = open_drive(&page, uuid);
    assert!(f.password.is_visible());
    assert!(f.note.label().contains("asked for on the start screen"));
    f.at_start.set_active(true);
    f.apply.emit_clicked();
    after_refresh(&page);
    assert!(f.note.label().starts_with("Type the drive's password"));
    f.password.set_text("wrong");
    f.apply.emit_clicked();
    let o = finish(&ui);
    assert!(!o.ok);
    assert_eq!(f.password.text(), "", "cleared after reading");
    ui.apps.last_outcome.replace(None);
    let open = ui.apps.progress.borrow().clone();
    if let Some(form) = open {
        form.dialog.force_close();
    }
    f.password.set_text("right password");
    f.apply.emit_clicked();
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(f.password.text(), "");
    let d = saved_drives(&dir).get(uuid).cloned().unwrap();
    assert!(d.encrypted);
    // Not unlocked now (the stand-in has no open copy): Locked, Unlock now.
    after_refresh(&page);
    assert!(
        drive_row(&page, uuid)
            .subtitle()
            .unwrap()
            .ends_with("Locked: the password wasn't given at start")
    );
    assert!(f.unlock.is_visible());
    assert!(!f.password.is_visible());
    f.unlock.emit_clicked();
    assert!(f.password.is_visible());
    f.password.set_text("right password");
    f.unlock.emit_clicked();
    settle("the unlock", || {
        udisks_log(&dir).contains(&format!("unlock {uuid}"))
    });
    assert_eq!(f.password.text(), "");
    // The password is in no file the page wrote.
    for name in ["drives.json", "udisks.log"] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        assert!(!text.contains("right password"), "{name}");
    }
}

#[gtk::test]
fn drives_gimbal_cant_or_shouldnt_mount_have_no_switch() {
    let (ui, dir) = drives_window("drives-other", |dir| {
        std::fs::write(
            dir.join("drives.json"),
            r#"{"version":1,"drives":[{"uuid":"GONE-1","fsType":"ext4","mountPoint":"/mnt/Old","label":"Old"}]}"#,
        )
        .unwrap();
    });
    let page = ui.drives.clone();
    assert!(
        drive_row(&page, "THEIRS-1")
            .subtitle()
            .unwrap()
            .ends_with("by the system's configuration")
    );
    let f = open_drive(&page, "THEIRS-1");
    assert!(!f.at_start.is_visible());
    assert!(f.note.label().contains("Gimbal leaves it alone"));
    page.nav.pop();
    assert!(
        drive_row(&page, "BITL-1")
            .subtitle()
            .unwrap()
            .ends_with("not supported")
    );
    let f = open_drive(&page, "BITL-1");
    assert!(!f.at_start.is_visible());
    page.nav.pop();
    // A drive that isn't connected can still be taken off the list.
    let titles: Vec<String> = page
        .groups
        .borrow()
        .iter()
        .map(|g| g.title().to_string())
        .collect();
    assert!(titles.contains(&"Not connected".to_string()), "{titles:?}");
    find_button(page.prefs.upcast_ref(), "drive-forget-GONE-1")
        .unwrap()
        .emit_clicked();
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert!(saved_drives(&dir).drives.is_empty());
}

// M4: Settings → Sound.

fn sound_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    window::show_sound(&ui);
    crate::sound_page::refresh(&ui.sound);
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
    (ui, dir)
}

fn sound_calls(ui: &Ui) -> Vec<String> {
    ui.sound.handle().unwrap().calls()
}

fn wait_call(ui: &Ui, call: &str) {
    settle(call, || sound_calls(ui).iter().any(|c| c == call));
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
}

type ChoiceRows = [(gm_core::sound::Choice, adw::ActionRow, gtk::CheckButton)];

/// The device's row (the first, for a device with ports).
fn radio(rows: &ChoiceRows, id: u32) -> gtk::CheckButton {
    rows.iter()
        .find(|(c, _, _)| c.id == id)
        .map(|(_, _, c)| c.clone())
        .unwrap()
}

fn port_row(rows: &ChoiceRows, port: &str) -> (adw::ActionRow, gtk::CheckButton) {
    rows.iter()
        .find(|(c, _, _)| c.port.as_deref() == Some(port))
        .map(|(_, r, c)| (r.clone(), c.clone()))
        .unwrap()
}

#[gtk::test]
fn the_sound_page_lists_devices_and_sets_the_output() {
    let (ui, _) = sound_window("sound-output");
    let page = ui.sound.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.sound_row.clone()));
    assert!(!page.status.is_visible());
    let titles: Vec<String> = page
        .output_rows
        .borrow()
        .iter()
        .map(|(_, r, _)| r.title().to_string())
        .collect();
    assert_eq!(
        titles,
        vec!["Speakers", "Headphones", "Bose QC45", "Recording"]
    );
    assert!(radio(&page.output_rows.borrow(), 41).is_active());
    // Headphones: a port of the same output, not plugged in, dimmed.
    let (phones, phones_radio) = port_row(&page.output_rows.borrow(), "analog-output-headphones");
    assert!(!phones_radio.is_active());
    assert_eq!(phones.subtitle().as_deref(), Some("Not plugged in"));
    assert!(phones.has_css_class("dim-label"));
    assert_eq!(page.volume.value(), 50.0);
    assert!(!page.mute.is_active());
    assert_eq!(page.balance.value(), -20.0);
    assert!(page.balance_row.is_visible());
    // Volume, mute, balance.
    page.volume.set_value(80.0);
    wait_call(&ui, "set-volume 41 80");
    page.mute.set_active(true);
    wait_call(&ui, "set-mute 41 1");
    page.balance.set_value(0.0);
    settle("the balance", || {
        sound_calls(&ui)
            .iter()
            .any(|c| c == "set-channels 41 80,80")
    });
    // Another output.
    radio(&page.output_rows.borrow(), 51).set_active(true);
    wait_call(&ui, "set-default 51");
    assert!(radio(&page.output_rows.borrow(), 51).is_active());
    assert!(page.mute.is_active(), "the headset is muted");
    // The input.
    assert!(radio(&page.input_rows.borrow(), 42).is_active());
    assert_eq!(page.input_volume.value(), 70.0);
    // Back to the laptop, on its headphones: the port, then the default.
    let (_, phones_radio) = port_row(&page.output_rows.borrow(), "analog-output-headphones");
    phones_radio.set_active(true);
    wait_call(&ui, "set-default 41");
    let calls = sound_calls(&ui);
    let port_at = calls
        .iter()
        .position(|c| c == "set-port 41 analog-output-headphones")
        .expect("the port was set");
    assert!(port_at < calls.iter().rposition(|c| c == "set-default 41").unwrap());
    let (_, phones_radio) = port_row(&page.output_rows.borrow(), "analog-output-headphones");
    assert!(phones_radio.is_active());
    let (_, speakers_radio) = port_row(&page.output_rows.borrow(), "analog-output-speaker");
    assert!(!speakers_radio.is_active());
}

#[gtk::test]
fn louder_than_100_is_a_switch_and_a_loud_value_is_never_lowered() {
    let (ui, dir) = sound_window("sound-louder");
    let page = ui.sound.clone();
    assert!(!page.louder.is_active());
    assert_eq!(page.volume.adjustment().upper(), 100.0);
    // "Recording" is at 126 % (set elsewhere): shown as it is.
    radio(&page.output_rows.borrow(), 60).set_active(true);
    wait_call(&ui, "set-default 60");
    assert_eq!(page.volume.value(), 126.0);
    assert_eq!(page.volume.adjustment().upper(), 126.0);
    assert!(
        !sound_calls(&ui)
            .iter()
            .any(|c| c.starts_with("set-volume 60")),
        "not lowered"
    );
    page.louder.set_active(true);
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
    assert_eq!(page.volume.adjustment().upper(), 150.0);
    let saved = std::fs::read_to_string(dir.join("sound.json")).unwrap();
    assert!(saved.contains("\"allowLouder\": true"), "{saved}");
}

#[gtk::test]
fn apps_have_their_volume_and_output_and_cards_their_mode() {
    let (ui, _) = sound_window("sound-apps");
    let page = ui.sound.clone();
    let apps = page.apps.borrow().clone();
    assert_eq!(apps.len(), 1);
    let (id, a) = &apps[0];
    assert_eq!(*id, 70);
    assert_eq!(a.row.title(), "Spotify");
    assert_eq!(a.volume.value(), 80.0);
    assert_eq!(a.output.selected(), 0, "on the default output");
    let model = a.output.model().unwrap();
    let item = |i: u32| {
        model
            .item(i)
            .and_downcast::<gtk::StringObject>()
            .unwrap()
            .string()
            .to_string()
    };
    assert_eq!(item(0), "Default (Speakers)");
    a.output.set_selected(3);
    wait_call(&ui, "move 70 60");
    a.mute.set_active(true);
    wait_call(&ui, "set-mute 70 1");
    // Cards: the laptop's and the headset's modes.
    let cards = page.cards.borrow().clone();
    let (_, wired, _) = cards.iter().find(|(c, _, _)| *c == 40).unwrap();
    assert_eq!(wired.selected(), 1);
    wired.set_selected(2);
    wait_call(&ui, "set-profile 40 output:hdmi-stereo");
    let (_, bt, _) = cards.iter().find(|(c, _, _)| *c == 50).unwrap();
    assert_eq!(
        items(bt),
        vec![
            "Music: high quality, no microphone",
            "Calls: with microphone",
            "Off"
        ]
    );
    bt.set_selected(1);
    wait_call(&ui, "set-profile 50 headset-head-unit");
}

#[gtk::test]
fn the_page_follows_changes_made_elsewhere_and_tests_speakers() {
    let (ui, _) = sound_window("sound-live");
    let page = ui.sound.clone();
    let sound = page.handle().unwrap();
    // Noctalia (or wpctl) sets the speakers to 30 % and mutes them.
    let mut st = sound.state();
    st.outputs[0].volumes = vec![30.0, 30.0];
    st.outputs[0].mute = true;
    sound.set_state(st);
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
    assert_eq!(page.volume.value(), 30.0);
    assert!(page.mute.is_active());
    assert!(sound_calls(&ui).is_empty(), "following isn't changing");
    // A new app appears.
    let mut st = sound.state();
    st.streams.push(gm_core::sound::Stream {
        id: 75,
        app: "Firefox".into(),
        media: "Video".into(),
        volumes: vec![100.0, 100.0],
        channels: vec!["FL".into(), "FR".into()],
        output: Some(41),
        ..Default::default()
    });
    sound.set_state(st);
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
    assert_eq!(page.apps.borrow().len(), 2);
    // Test…
    page.test.emit_clicked();
    settle("the test dialog", || page.test_dialog.borrow().is_some());
    let dialog = page.test_dialog.borrow().clone().unwrap();
    find_button(dialog.upcast_ref(), "sound-test-FL")
        .unwrap()
        .emit_clicked();
    wait_call(&ui, "test alsa_output.pci-0000_00_1f.3.analog-stereo FL");
    dialog.force_close();
}

#[gtk::test]
fn without_a_sound_system_the_page_says_so() {
    let dir = fake_file("sound-none", "");
    let page = crate::sound_page::build(None, false, dir.with_extension("json"));
    assert!(page.status.is_visible());
    assert!(!page.output_group.is_visible());
}

#[gtk::test]
fn an_app_playing_elsewhere_shows_that_output() {
    let (ui, _) = sound_window("sound-app-elsewhere");
    let page = ui.sound.clone();
    let sound = page.handle().unwrap();
    // Spotify plays on "Recording" (moved there elsewhere).
    let mut st = sound.state();
    st.streams[0].output = Some(60);
    sound.set_state(st);
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
    let apps = page.apps.borrow().clone();
    assert_eq!(apps[0].1.output.selected(), 3, "Recording");
}

// M5: Settings → Bluetooth.

use gm_core::bluetooth::Request;
use gm_core::bluetooth::testing::{ADAPTER as HCI0, HEADSET, KEYBOARD, MOUSE};

fn bt_window(name: &str) -> Rc<Ui> {
    let (ui, _, _) = window_with_apps(name, "no-device\n");
    window::show_bluetooth(&ui);
    crate::bluetooth_page::refresh(&ui.bluetooth);
    spin();
    ui
}

fn spin() {
    for _ in 0..10 {
        glib::MainContext::default().iteration(false);
    }
}

fn bt_calls(ui: &Ui) -> Vec<String> {
    ui.bluetooth.handle().unwrap().calls()
}

fn wait_bt(ui: &Ui, call: &str) {
    settle(call, || bt_calls(ui).iter().any(|c| c == call));
    spin();
}

fn device_row(ui: &Ui, path: &str) -> (adw::ActionRow, gtk::Button) {
    ui.bluetooth
        .device_rows
        .borrow()
        .iter()
        .find(|(p, _, _)| p == path)
        .map(|(_, r, b)| (r.clone(), b.clone()))
        .unwrap()
}

fn prompt_body(ui: &Ui) -> String {
    settle("the agent's question", || {
        ui.bluetooth.prompt.borrow().is_some()
    });
    ui.bluetooth
        .prompt
        .borrow()
        .as_ref()
        .unwrap()
        .body()
        .to_string()
}

fn respond(ui: &Ui, response: &str) {
    let d = ui.bluetooth.prompt.borrow().clone().unwrap();
    d.emit_by_name::<()>("response", &[&response]);
    spin();
}

#[gtk::test]
fn the_bluetooth_page_lists_my_devices_and_sets_power_and_name() {
    let ui = bt_window("bt-list");
    let page = ui.bluetooth.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.bluetooth_row.clone()));
    assert!(!page.status.is_visible());
    let titles: Vec<String> = page
        .device_rows
        .borrow()
        .iter()
        .map(|(_, r, _)| r.title().to_string())
        .collect();
    assert_eq!(titles, vec!["Soundcore Flare 2", "MX Anywhere 3"]);
    let (headset, b) = device_row(&ui, HEADSET);
    assert_eq!(
        headset.subtitle().as_deref(),
        Some("Connected · Battery 80 %")
    );
    assert_eq!(b.label().as_deref(), Some("Disconnect"));
    // Connect the mouse: it moves up with the connected ones.
    let (_, b) = device_row(&ui, MOUSE);
    assert_eq!(b.label().as_deref(), Some("Connect"));
    b.emit_clicked();
    wait_bt(&ui, &format!("connect {MOUSE}"));
    let (mouse, b) = device_row(&ui, MOUSE);
    assert_eq!(mouse.subtitle().as_deref(), Some("Connected"));
    assert_eq!(b.label().as_deref(), Some("Disconnect"));
    let first = page.device_rows.borrow()[0].0.clone();
    assert_eq!(first, MOUSE, "both connected: by name");
    // A change made elsewhere (Noctalia, the device) shows at once.
    let bt = page.handle().unwrap();
    let mut st = bt.state();
    st.devices
        .iter_mut()
        .find(|d| d.path == HEADSET)
        .unwrap()
        .battery = Some(35);
    bt.set_state(st);
    spin();
    assert_eq!(
        device_row(&ui, HEADSET).0.subtitle().as_deref(),
        Some("Connected · Battery 35 %")
    );
    // This computer's name, and off.
    assert_eq!(page.name.text(), "kyle-framework");
    page.name.set_text("laptop");
    page.name.emit_by_name::<()>("apply", &[]);
    wait_bt(&ui, &format!("adapter-name {HCI0} laptop"));
    page.power.set_active(false);
    wait_bt(&ui, &format!("power {HCI0} 0"));
    assert!(!page.devices_group.is_visible());
    assert!(!page.actions_group.is_visible());
}

#[gtk::test]
fn a_blocked_radio_says_so_and_turning_on_clears_it() {
    let ui = bt_window("bt-radio");
    let page = ui.bluetooth.clone();
    let bt = page.handle().unwrap();
    let mut st = bt.state();
    st.radio.soft_blocked = true;
    st.adapters[0].powered = false;
    bt.set_state(st);
    spin();
    assert!(page.power.subtitle().unwrap().contains("airplane mode"));
    page.power.set_active(true);
    wait_bt(&ui, &format!("power {HCI0} 1"));
    let calls = bt_calls(&ui);
    assert_eq!(calls[0], "rfkill unblock");
    assert!(page.devices_group.is_visible());
    // A hardware switch: the page can't turn it on.
    let mut st = bt.state();
    st.radio.hard_blocked = true;
    st.adapters[0].powered = false;
    bt.set_state(st);
    spin();
    assert!(!page.power.is_sensitive());
    assert!(page.power.subtitle().unwrap().contains("switch or key"));
}

#[gtk::test]
fn a_device_page_renames_trusts_blocks_and_forgets() {
    let ui = bt_window("bt-device");
    let page = ui.bluetooth.clone();
    device_row(&ui, MOUSE)
        .0
        .emit_by_name::<()>("activated", &[]);
    spin();
    let dp = page.device_page.borrow().clone().unwrap();
    assert_eq!(dp.kind.subtitle().as_deref(), Some("Mouse"));
    assert!(!dp.battery.is_visible());
    assert!(!dp.sound.is_visible(), "not a sound device");
    assert!(dp.trusted.is_active());
    assert!(!dp.reset.is_visible());
    assert_eq!(
        dp.services.subtitle().as_deref(),
        Some("Keyboard, mouse or controller")
    );
    dp.name.set_text("Work mouse");
    dp.name.emit_by_name::<()>("apply", &[]);
    wait_bt(&ui, &format!("rename {MOUSE} Work mouse"));
    assert_eq!(dp.nav_page.title(), "Work mouse");
    assert!(dp.reset.is_visible(), "its own name differs now");
    dp.reset.emit_by_name::<()>("activated", &[]);
    wait_bt(&ui, &format!("rename {MOUSE} "));
    assert_eq!(dp.name.text(), "MX Anywhere 3");
    dp.trusted.set_active(false);
    wait_bt(&ui, &format!("trust {MOUSE} 0"));
    dp.blocked.set_active(true);
    wait_bt(&ui, &format!("block {MOUSE} 1"));
    assert!(!dp.connected.is_sensitive());
    assert_eq!(
        device_row(&ui, MOUSE).0.subtitle().as_deref(),
        Some("Blocked")
    );
    // Forget, after the question.
    dp.forget.emit_by_name::<()>("activated", &[]);
    settle("the forget question", || {
        page.forget_dialog.borrow().is_some()
    });
    let d = page.forget_dialog.borrow().clone().unwrap();
    assert_eq!(d.heading().as_deref(), Some("Forget MX Anywhere 3?"));
    d.emit_by_name::<()>("response", &[&"forget"]);
    wait_bt(&ui, &format!("forget {MOUSE}"));
    settle("back to the list", || page.device_page.borrow().is_none());
    assert_eq!(page.device_rows.borrow().len(), 1);
    // A headset's page offers its sound settings, which open Sound.
    device_row(&ui, HEADSET)
        .0
        .emit_by_name::<()>("activated", &[]);
    spin();
    let dp = page.device_page.borrow().clone().unwrap();
    assert!(dp.sound.is_visible());
    assert_eq!(dp.battery.subtitle().as_deref(), Some("80 %"));
    dp.sound.emit_by_name::<()>("activated", &[]);
    spin();
    assert_eq!(ui.pages.selected_row(), Some(ui.sound_row.clone()));
}

#[gtk::test]
fn adding_a_device_scans_and_pairs_with_its_own_agent() {
    let ui = bt_window("bt-add");
    let page = ui.bluetooth.clone();
    let bt = page.handle().unwrap();
    page.add.emit_by_name::<()>("activated", &[]);
    wait_bt(&ui, &format!("discover {HCI0} 1"));
    // Its own agent, not BlueZ's default (BT3).
    assert_eq!(bt_calls(&ui)[0], "agent on");
    assert!(!bt_calls(&ui).iter().any(|c| c == "agent default"));
    let ad = page.add_dialog.borrow().clone().unwrap();
    let near = |ad: &crate::bluetooth_page::AddDialog| -> Vec<String> {
        ad.rows
            .borrow()
            .iter()
            .map(|(_, r)| r.title().to_string())
            .collect()
    };
    assert_eq!(near(&ad), vec!["K380"]);
    ad.unnamed.set_active(true);
    spin();
    assert_eq!(near(&ad), vec!["AA-BB-CC-DD-EE-02", "K380"]);
    // Turned down: it says so, and the list stays.
    bt.set_fake_pairing(Some(Request::Confirm(123456)));
    let k380 = |ad: &crate::bluetooth_page::AddDialog| {
        ad.rows
            .borrow()
            .iter()
            .find(|(p, _)| p == KEYBOARD)
            .map(|(_, r)| r.clone())
            .unwrap()
    };
    k380(&ad).emit_by_name::<()>("activated", &[]);
    assert_eq!(prompt_body(&ui), "Does K380 show 123456?");
    respond(&ui, "no");
    settle("the refusal", || {
        ad.status.label().contains("Pairing was turned down.")
    });
    assert!(page.add_dialog.borrow().is_some());
    // Yes: paired, the dialog closes, scanning and the agent stop.
    k380(&ad).emit_by_name::<()>("activated", &[]);
    prompt_body(&ui);
    respond(&ui, "yes");
    wait_bt(&ui, &format!("paired {KEYBOARD}"));
    settle("the dialog closes", || page.add_dialog.borrow().is_none());
    wait_bt(&ui, "agent off");
    let calls = bt_calls(&ui);
    assert_eq!(
        calls.last().map(String::as_str),
        Some(&*format!("discover {HCI0} 0"))
    );
    assert!(
        page.device_rows
            .borrow()
            .iter()
            .any(|(p, _, _)| p == KEYBOARD)
    );
}

#[gtk::test]
fn a_pin_is_typed_and_a_shown_code_closes_when_pairing_ends() {
    let ui = bt_window("bt-pin");
    let page = ui.bluetooth.clone();
    let bt = page.handle().unwrap();
    bt.set_fake_pairing(Some(Request::PinCode));
    page.add.emit_by_name::<()>("activated", &[]);
    wait_bt(&ui, &format!("discover {HCI0} 1"));
    let ad = page.add_dialog.borrow().clone().unwrap();
    let row = ad.rows.borrow()[0].1.clone();
    row.emit_by_name::<()>("activated", &[]);
    assert!(prompt_body(&ui).contains("Type the PIN for K380"));
    let entry = page.prompt_entry.borrow().clone().unwrap();
    let d = page.prompt.borrow().clone().unwrap();
    assert!(!d.is_response_enabled("pair"), "nothing typed yet");
    entry.set_text("0000");
    assert!(d.is_response_enabled("pair"));
    respond(&ui, "pair");
    wait_bt(&ui, "answer pin 0000");
    assert_eq!(entry.text(), "", "cleared after reading");
    settle("the dialog closes", || page.add_dialog.borrow().is_none());
    // A keyboard shows the code to type; it goes when pairing ends.
    let mut st = bt.state();
    st.devices.push(gm_core::bluetooth::Device {
        path: "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_03".into(),
        adapter: HCI0.into(),
        address: "AA:BB:CC:DD:EE:03".into(),
        name: Some("Keys".into()),
        alias: "Keys".into(),
        icon: "input-keyboard".into(),
        ..Default::default()
    });
    bt.set_state(st);
    bt.set_fake_pairing(Some(Request::DisplayPasskey(4321)));
    page.add.emit_by_name::<()>("activated", &[]);
    settle("the dialog", || page.add_dialog.borrow().is_some());
    spin();
    let ad = page.add_dialog.borrow().clone().unwrap();
    let keys = ad
        .rows
        .borrow()
        .iter()
        .find(|(_, r)| r.title() == "Keys")
        .map(|(_, r)| r.clone())
        .unwrap();
    keys.emit_by_name::<()>("activated", &[]);
    settle("paired", || {
        bt_calls(&ui)
            .iter()
            .any(|c| c.starts_with("paired /org/bluez/hci0/dev_AA_BB_CC_DD_EE_03"))
    });
    spin();
    assert!(page.prompt.borrow().is_none(), "closed when pairing ended");
}

#[gtk::test]
fn find_this_one_is_the_default_agent_only_while_open() {
    let ui = bt_window("bt-find");
    let page = ui.bluetooth.clone();
    let bt = page.handle().unwrap();
    page.find.emit_by_name::<()>("activated", &[]);
    wait_bt(&ui, &format!("discoverable {HCI0} 1"));
    assert_eq!(&bt_calls(&ui)[..2], &["agent on", "agent default"]);
    let fd = page.find_dialog.borrow().clone().unwrap();
    assert_eq!(fd.left.label(), "3:00 left");
    // A phone pairs with this computer: the question shows here.
    bt.fake_ask(KEYBOARD, Request::Authorize);
    assert_eq!(prompt_body(&ui), "K380 wants to pair with this computer.");
    respond(&ui, "yes");
    wait_bt(&ui, "answer yes");
    // BlueZ cancels a later one: its prompt closes and is turned down.
    bt.fake_ask(KEYBOARD, Request::Confirm(7));
    prompt_body(&ui);
    bt.fake_cancel();
    spin();
    assert!(page.prompt.borrow().is_none());
    wait_bt(&ui, "answer no");
    // Closed: not discoverable, the agent gone, nothing more asked here.
    fd.dialog.force_close();
    wait_bt(&ui, &format!("discoverable {HCI0} 0"));
    assert!(bt_calls(&ui).iter().any(|c| c == "agent off"));
    assert!(!bt.has_agent());
    bt.fake_ask(KEYBOARD, Request::Authorize);
    spin();
    assert!(page.prompt.borrow().is_none());
}

#[gtk::test]
fn without_bluetooth_the_page_says_so() {
    let page = crate::bluetooth_page::build(None, false);
    assert!(page.status.is_visible());
    assert_eq!(
        page.status.description().as_deref(),
        Some("Bluetooth isn't running on this computer.")
    );
    assert!(!page.radio_group.is_visible());
    let page = crate::bluetooth_page::build(
        Some(gm_system::bluetooth::Bluetooth::fake(
            gm_core::bluetooth::State::default(),
        )),
        false,
    );
    assert_eq!(
        page.status.description().as_deref(),
        Some("This computer has no Bluetooth.")
    );
}

// M6: Settings → Keyboard.

/// The window on Settings → Keyboard, with the system's Mango config as
/// gimbal-nix generates it (US Workman, the stock repeat).
fn kb_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    std::fs::write(
        dir.join("mango-config.conf"),
        "repeat_rate=25\nrepeat_delay=600\nxkb_rules_model=pc105\nxkb_rules_layout=us\nxkb_rules_variant=workman\n",
    )
    .unwrap();
    crate::keyboard_page::load(&ui.keyboard);
    window::show_keyboard(&ui);
    spin();
    (ui, dir)
}

fn kb_titles(ui: &Ui) -> Vec<String> {
    ui.keyboard
        .layout_rows
        .borrow()
        .iter()
        .map(|r| r.title().to_string())
        .collect()
}

fn kb_conf(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("keyboard.conf")).unwrap_or_default()
}

fn kb_button(ui: &Ui, name: &str) -> gtk::Button {
    find_button(ui.keyboard.root.upcast_ref(), name).unwrap_or_else(|| panic!("no {name}"))
}

#[gtk::test]
fn the_keyboard_page_adds_a_layout_and_writes_the_desktops_settings() {
    let (ui, dir) = kb_window("kb-desktop");
    let page = ui.keyboard.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.keyboard_row.clone()));
    assert_eq!(kb_titles(&ui), vec!["English (Workman)"]);
    assert_eq!(
        page.layout_rows.borrow()[0].subtitle().as_deref(),
        Some("Main layout")
    );
    assert!(!page.switch.is_visible(), "one layout: nothing to switch");
    assert!(find_button(page.root.upcast_ref(), "kb-remove-0").is_none());
    assert_eq!(page.delay.value(), 600.0);
    assert!(!dir.join("keyboard.conf").exists(), "nothing written yet");
    // Add German: search, choose.
    page.add.emit_clicked();
    settle("the add dialog", || page.add_dialog.borrow().is_some());
    let ad = page.add_dialog.borrow().clone().unwrap();
    ad.search.set_text("german dead");
    settle("the search", || {
        ad.results
            .first_child()
            .is_some_and(|r| r.widget_name() == "kb-add-de-nodeadkeys")
    });
    ad.search.set_text("german");
    settle("both", || {
        let mut n = 0;
        let mut c = ad.results.first_child();
        while let Some(w) = c {
            n += 1;
            c = w.next_sibling();
        }
        n == 2
    });
    let first = ad.results.first_child().unwrap();
    assert_eq!(first.widget_name(), "kb-add-de-");
    first
        .downcast::<adw::ActionRow>()
        .unwrap()
        .emit_by_name::<()>("activated", &[]);
    settle("the dialog closes", || page.add_dialog.borrow().is_none());
    assert_eq!(kb_titles(&ui), vec!["English (Workman)", "German"]);
    let conf = kb_conf(&dir);
    assert!(conf.contains("xkb_rules_layout=us,de\n"), "{conf}");
    assert!(conf.contains("xkb_rules_variant=workman,\n"), "{conf}");
    assert!(
        conf.contains("bind=SUPER+ALT,space,switch_keyboard_layout\n"),
        "{conf}"
    );
    assert!(page.switch.is_visible());
    assert!(
        !dir.join("keyboard.json").exists(),
        "an extra layout needs no rebuild"
    );
    assert!(ui.apps.last_outcome.borrow().is_none());
    // The switch key, Caps Lock, Compose, Num Lock.
    page.switch.set_selected(1);
    assert!(kb_conf(&dir).contains("bind=CTRL+ALT,space,switch_keyboard_layout\n"));
    page.caps.set_selected(2);
    page.compose.set_selected(1);
    page.numlock.set_active(true);
    let conf = kb_conf(&dir);
    assert!(
        conf.contains("xkb_rules_options=caps:escape,compose:ralt\n"),
        "{conf}"
    );
    assert!(conf.contains("numlock_on=1\n"), "{conf}");
    // Caps Lock as the switch key: its own choice gives way.
    page.switch.set_selected(3);
    assert!(!page.caps.is_sensitive());
    assert!(kb_conf(&dir).contains("xkb_rules_options=grp:caps_toggle,compose:ralt\n"));
    assert!(!kb_conf(&dir).contains("switch_keyboard_layout"));
    // Repeat: the sliders wait a moment, then write; off is rate 0.
    page.delay.set_value(400.0);
    page.rate.set_value(40.0);
    crate::keyboard_page::flush(&page);
    let conf = kb_conf(&dir);
    assert!(
        conf.contains("repeat_rate=40\nrepeat_delay=400\n"),
        "{conf}"
    );
    page.repeat.set_active(false);
    assert!(kb_conf(&dir).contains("repeat_rate=0\n"));
    assert!(!page.delay_row.is_sensitive());
    // Remove German: one layout, no shortcut.
    kb_button(&ui, "kb-remove-1").emit_clicked();
    spin();
    assert_eq!(kb_titles(&ui), vec!["English (Workman)"]);
    assert!(kb_conf(&dir).contains("xkb_rules_layout=us\n"));
    assert!(kb_conf(&dir).contains("xkb_rules_options=caps:escape,compose:ralt\n"));
    // Read back as it was saved.
    crate::keyboard_page::load(&page);
    assert_eq!(page.caps.selected(), 2);
    assert!(page.numlock.is_active());
    // The try field is there.
    assert!(WidgetExt::is_visible(&page.try_it));
}

#[gtk::test]
fn a_new_main_layout_goes_to_gimbald_and_comes_back_if_it_fails() {
    let (ui, dir) = kb_window("kb-main");
    let page = ui.keyboard.clone();
    crate::keyboard_page::add_layout(&page, "de", "");
    spin();
    assert!(ui.apps.last_outcome.borrow().is_none());
    // German up: the main layout changes, at once on the desktop, and
    // through gimbald for the boot and login screens.
    kb_button(&ui, "kb-up-1").emit_clicked();
    assert!(kb_conf(&dir).contains("xkb_rules_layout=de,us\n"));
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        gm_core::keyboard::KeyboardFile::parse(
            &std::fs::read_to_string(dir.join("keyboard.json")).unwrap()
        )
        .unwrap(),
        gm_core::keyboard::KeyboardFile::new("de", "")
    );
    assert!(page.status.label().starts_with("Keyboard layout: German."));
    assert_eq!(kb_titles(&ui), vec!["German", "English (Workman)"]);
    // A failure puts the page and keyboard.conf back.
    std::fs::write(
        dir.join("keyboard-fails"),
        "Couldn't change the keyboard layout to English (Workman). Nothing was changed.",
    )
    .unwrap();
    ui.apps.last_outcome.replace(None);
    kb_button(&ui, "kb-up-1").emit_clicked();
    let o = finish(&ui);
    assert!(!o.ok);
    settle("put back", || {
        kb_titles(&ui) == vec!["German", "English (Workman)"]
    });
    assert!(kb_conf(&dir).contains("xkb_rules_layout=de,us\n"));
    assert!(page.status.has_css_class("error"));
    assert!(
        page.status
            .label()
            .starts_with("Couldn't change the keyboard layout")
    );
}

#[gtk::test]
fn the_layout_in_use_follows_mango() {
    let (ui, _) = kb_window("kb-active");
    let page = ui.keyboard.clone();
    crate::keyboard_page::add_layout(&page, "de", "");
    crate::keyboard_page::set_active(&page, "German");
    let rows = page.layout_rows.borrow().clone();
    assert_eq!(rows[0].subtitle().as_deref(), Some("Main layout"));
    assert_eq!(rows[1].subtitle().as_deref(), Some("In use now"));
    crate::keyboard_page::set_active(&page, "English (Workman)");
    let rows = page.layout_rows.borrow().clone();
    assert_eq!(
        rows[0].subtitle().as_deref(),
        Some("Main layout · In use now")
    );
}

// M6b: Settings → Keyboard → Keyboard shortcuts.

const GIMBAL_SHORTCUTS: &str =
    include_str!("../../gm-core/tests/fixtures/gimbal-default-shortcuts.conf");

fn sc_window(name: &str) -> (Rc<Ui>, PathBuf, Rc<crate::shortcuts_page::ShortcutsPage>) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    std::fs::write(dir.join("default-shortcuts.conf"), GIMBAL_SHORTCUTS).unwrap();
    window::show_shortcuts(&ui);
    spin();
    let page = ui.keyboard.shortcuts.borrow().clone().unwrap();
    (ui, dir, page)
}

fn sc_row(page: &crate::shortcuts_page::ShortcutsPage, action: &str) -> gm_core::shortcuts::Row {
    page.data
        .borrow()
        .iter()
        .find(|r| r.action == action)
        .cloned()
        .unwrap_or_else(|| panic!("no row {action}"))
}

/// Any widget by name, under `w`.
fn find_widget(w: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if w.widget_name() == name {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(f) = find_widget(&x, name) {
            return Some(f);
        }
        c = x.next_sibling();
    }
    None
}

fn sc_conf(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("shortcuts.conf")).unwrap_or_default()
}

fn combo(mods: &str, key: &str) -> gm_core::shortcuts::Combo {
    gm_core::shortcuts::Combo::parse(mods, key).unwrap()
}

#[gtk::test]
fn the_shortcuts_page_lists_everything_in_words_and_searches() {
    let (ui, _, page) = sc_window("sc-list");
    assert_eq!(ui.pages.selected_row(), Some(ui.keyboard_row.clone()));
    let rows = page.rows.borrow().clone();
    assert!(rows.len() > 100, "{}", rows.len());
    let close = rows
        .iter()
        .find(|(r, _)| r.action == "killclient" && r.keys == Some(combo("ALT", "q")))
        .unwrap();
    assert_eq!(close.1.title(), "Close the window");
    // Nothing without words.
    assert!(!rows.iter().any(|(r, _)| r.words.starts_with("Mango:")));
    // A potential one: no shortcut yet, can be set.
    let wifi = rows
        .iter()
        .find(|(r, _)| r.action == "spawn,noctalia msg wifi-toggle")
        .unwrap();
    assert!(wifi.0.keys.is_none());
    assert!(
        find_button(
            wifi.1.upcast_ref(),
            "sc-edit-spawn,noctalia msg wifi-toggle@"
        )
        .is_some()
    );
    // Mouse and gestures: listed, not editable.
    let gesture = rows
        .iter()
        .find(|(r, _)| r.action == "enteroverview")
        .unwrap();
    assert!(find_button(gesture.1.upcast_ref(), "sc-edit-enteroverview@NONE,4 up").is_none());
    // Search by keys, then by words.
    page.search.set_text("alt+q");
    settle("the search", || page.rows.borrow().len() < 10);
    let found: Vec<String> = page
        .rows
        .borrow()
        .iter()
        .map(|(r, _)| r.words.clone())
        .collect();
    assert!(found.contains(&"Close the window".to_string()), "{found:?}");
    page.search.set_text("screenshot");
    settle("the search", || {
        page.rows
            .borrow()
            .iter()
            .all(|(r, _)| r.words.contains("creenshot"))
    });
    assert!(page.rows.borrow().len() >= 4);
    // Super+/ is the cheat sheet (SK8).
    page.search.set_text("super+/");
    settle("the search", || {
        page.rows
            .borrow()
            .iter()
            .any(|(r, _)| r.action == gm_core::shortcuts::SHOW_SHORTCUTS)
    });
}

#[gtk::test]
fn changing_a_shortcut_by_pressing_keys_with_a_conflict() {
    let (_ui, dir, page) = sc_window("sc-change");
    // Close the window: Alt+Q → Super+W (free).
    find_button(page.nav_page.upcast_ref(), "sc-edit-killclient@ALT,q")
        .unwrap()
        .emit_clicked();
    settle("the capture dialog", || page.capture.borrow().is_some());
    let cap = page.capture.borrow().clone().unwrap();
    crate::shortcuts_page::keys_pressed(&page, &cap, combo("SUPER", "w"));
    settle("closed", || page.capture.borrow().is_none());
    let conf = sc_conf(&dir);
    assert!(conf.contains("bind=SUPER,w,killclient\n"), "{conf}");
    assert!(!conf.contains("ALT,q,killclient"), "{conf}");
    assert!(
        page.data
            .borrow()
            .iter()
            .any(|r| r.action == "killclient" && r.keys == Some(combo("SUPER", "w")))
    );
    let (_, row) = page
        .rows
        .borrow()
        .iter()
        .find(|(r, _)| r.action == "killclient" && r.keys == Some(combo("SUPER", "w")))
        .cloned()
        .unwrap();
    assert_eq!(row.subtitle().as_deref(), Some("Changed. Gimbal's: Alt+Q"));
    // Night light gets Super+W: it's taken, so it asks first.
    find_button(
        page.nav_page.upcast_ref(),
        "sc-edit-spawn,noctalia msg nightlight-toggle@",
    )
    .unwrap()
    .emit_clicked();
    settle("the capture dialog", || page.capture.borrow().is_some());
    let cap = page.capture.borrow().clone().unwrap();
    crate::shortcuts_page::keys_pressed(&page, &cap, combo("SUPER", "w"));
    assert!(cap.use_it.is_visible());
    assert!(
        cap.prompt
            .label()
            .starts_with("Super+W already does “Close the window”."),
        "{}",
        cap.prompt.label()
    );
    assert!(cap.prompt.label().contains("Gimbal relies on it"));
    cap.use_it.emit_clicked();
    settle("closed", || page.capture.borrow().is_none());
    let conf = sc_conf(&dir);
    assert!(
        conf.contains("bind=SUPER,w,spawn,noctalia msg nightlight-toggle\n"),
        "{conf}"
    );
    assert!(!conf.contains("SUPER,w,killclient"), "{conf}");
    assert!(
        sc_row(&page, "spawn,noctalia msg nightlight-toggle")
            .keys
            .is_some()
    );
    // Close the window back to default.
    let close = page
        .data
        .borrow()
        .iter()
        .find(|r| r.action == "killclient" && r.default == Some(combo("ALT", "q")))
        .cloned()
        .unwrap();
    crate::shortcuts_page::reset_row(&page, &close);
    assert!(sc_conf(&dir).contains("bind=ALT,q,killclient\n"));
    // Reset all: Gimbal's again.
    let reset = find_widget(page.nav_page.upcast_ref(), "sc-reset-all").unwrap();
    reset.emit_by_name::<()>("activated", &[]);
    settle("the question", || page.reset_dialog.borrow().is_some());
    let d = page.reset_dialog.borrow().clone().unwrap();
    d.emit_by_name::<()>("response", &[&"reset"]);
    spin();
    let conf = sc_conf(&dir);
    assert!(!conf.contains("nightlight"), "{conf}");
    assert_eq!(
        gm_core::shortcuts::Changes::parse(
            std::fs::read_to_string(dir.join("shortcuts.json"))
                .ok()
                .as_deref()
        )
        .changes
        .len(),
        0
    );
}

#[gtk::test]
fn removing_a_shortcut_and_the_keyboard_page_row() {
    let (ui, dir, page) = sc_window("sc-remove");
    find_button(
        page.nav_page.upcast_ref(),
        "sc-edit-togglefloating@ALT,backslash",
    )
    .unwrap()
    .emit_clicked();
    settle("the capture dialog", || page.capture.borrow().is_some());
    let cap = page.capture.borrow().clone().unwrap();
    assert!(cap.remove.is_visible());
    cap.remove.emit_clicked();
    settle("closed", || page.capture.borrow().is_none());
    assert!(!sc_conf(&dir).contains("togglefloating"));
    let floating = sc_row(&page, "togglefloating");
    assert!(floating.keys.is_none());
    assert!(floating.changed());
    // Back on the Keyboard page, the row opens the page again.
    ui.keyboard.nav.pop();
    settle("back", || ui.keyboard.shortcuts.borrow().is_none());
    ui.keyboard
        .shortcuts_row
        .emit_by_name::<()>("activated", &[]);
    settle("open again", || ui.keyboard.shortcuts.borrow().is_some());
}

// M7: hold a key for accents, on the Keyboard page.

#[gtk::test]
fn the_accents_switch_the_app_list_and_the_note() {
    let (ui, dir) = kb_window("kb-accents");
    let page = ui.keyboard.clone();
    let saved = || {
        gm_core::accents::AccentsSettings::parse(
            std::fs::read_to_string(dir.join("accents.json"))
                .ok()
                .as_deref(),
        )
    };
    assert!(page.accents.is_active(), "on by default (HA5)");
    assert!(!page.accents_note.is_visible() || page.accents_note.label().contains("isn't running"));
    // Off, then on again: on starts the service.
    page.accents.set_active(false);
    assert!(!saved().on);
    assert!(!page.accents_apps.is_sensitive());
    page.accents.set_active(true);
    assert!(saved().on);
    assert!(dir.join("accents.started").exists());
    // Another input method has it: the note says so.
    std::fs::write(dir.join("accents.status"), "unavailable\n").unwrap();
    crate::keyboard_page::fill_accents(&page);
    assert!(page.accents_note.is_visible());
    assert!(
        page.accents_note
            .label()
            .starts_with("Another input method is running")
    );
    std::fs::write(dir.join("accents.status"), "running\n").unwrap();
    crate::keyboard_page::fill_accents(&page);
    assert!(!page.accents_note.is_visible());
    // Add an open app; terminals aren't offered (they're always off).
    std::fs::write(
        dir.join("clients.txt"),
        "com.mitchellh.ghostty\nsteam_app_570\norg.mozilla.firefox\n",
    )
    .unwrap();
    page.accents_add.emit_clicked();
    settle("the apps dialog", || page.apps_dialog.borrow().is_some());
    let d = page.apps_dialog.borrow().clone().unwrap();
    assert!(find_widget(d.upcast_ref(), "kb-accents-app-com.mitchellh.ghostty").is_none());
    let game = find_widget(d.upcast_ref(), "kb-accents-app-steam_app_570").unwrap();
    game.downcast::<adw::ActionRow>()
        .unwrap()
        .emit_by_name::<()>("activated", &[]);
    settle("closed", || page.apps_dialog.borrow().is_none());
    assert_eq!(saved().off_in, vec!["steam_app_570".to_string()]);
    assert_eq!(page.accents_rows.borrow().len(), 1);
    // And off the list again.
    kb_button(&ui, "kb-accents-remove-0").emit_clicked();
    assert!(saved().off_in.is_empty());
}

// M8: Settings → Mouse & touchpad.

/// Mango's device list: a laptop's touchpad (with its "Mouse" twin) and a
/// USB mouse.
const PT_DEVICES: &str = r#"{"devices":[
{"name":"PIXA3854:00 093A:0274 Touchpad","types":["pointer","trackpad"],"vendor":2362,"product":628},
{"name":"PIXA3854:00 093A:0274 Mouse","types":["pointer"],"vendor":2362,"product":628},
{"name":"Logitech USB Optical Mouse","types":["pointer"],"vendor":1133,"product":49228},
{"name":"AT Translated Set 2 keyboard","types":["keyboard"],"vendor":1,"product":1}]}"#;

fn pt_window(name: &str, devices: Option<&str>) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    std::fs::write(
        dir.join("mango-config.conf"),
        "disable_trackpad=0\ntap_to_click=1\ntap_and_drag=1\ndrag_lock=1\ntrackpad_natural_scrolling=0\ntrackpad_disable_while_typing=1\nmouse_natural_scrolling=0\n",
    )
    .unwrap();
    std::fs::write(dir.join("default-shortcuts.conf"), GIMBAL_SHORTCUTS).unwrap();
    if let Some(d) = devices {
        std::fs::write(dir.join("devices.json"), d).unwrap();
    }
    window::show_mouse(&ui);
    spin();
    (ui, dir)
}

fn pt_conf(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("pointer.conf")).unwrap_or_default()
}

#[gtk::test]
fn the_mouse_page_writes_each_setting_to_pointer_conf() {
    let (ui, dir) = pt_window("pt-settings", Some(PT_DEVICES));
    let page = ui.mouse.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.mouse_row.clone()));
    // What's in effect: gimbal-nix's values, nothing written yet.
    assert!(page.tap.is_active());
    assert!(page.typing.is_active());
    assert!(!page.tp_natural.is_active());
    assert!(page.middle_paste.is_active());
    assert!(!dir.join("pointer.conf").exists());
    // Each setting.
    page.tap.set_active(false);
    assert!(pt_conf(&dir).contains("tap_to_click=0\n"));
    page.tp_natural.set_active(true);
    assert!(pt_conf(&dir).contains("trackpad_natural_scrolling=1\n"));
    page.tp_mode.set_selected(2);
    assert!(pt_conf(&dir).contains("trackpad_send_events_mode=2\n"));
    page.tap_drag.set_active(false);
    assert!(pt_conf(&dir).contains("tap_and_drag=0\n"));
    assert!(!page.drag_lock.is_sensitive());
    page.tap_drag.set_active(true);
    page.drag_lock.set_active(false);
    assert!(pt_conf(&dir).contains("drag_lock=0\n"));
    page.tp_scroll.set_selected(1);
    assert!(pt_conf(&dir).contains("trackpad_scroll_method=2\n"));
    page.right_click.set_selected(1);
    assert!(pt_conf(&dir).contains("trackpad_click_method=2\n"));
    page.typing.set_active(false);
    assert!(pt_conf(&dir).contains("trackpad_disable_while_typing=0\n"));
    page.mouse_accel.set_active(false);
    assert!(pt_conf(&dir).contains("mouse_accel_profile=1\n"));
    page.mouse_natural.set_active(true);
    assert!(pt_conf(&dir).contains("mouse_natural_scrolling=1\n"));
    page.left_handed.set_active(true);
    let conf = pt_conf(&dir);
    assert!(conf.contains("mouse_left_handed=1\n") && conf.contains("trackpad_left_handed=1\n"));
    page.middle_paste.set_active(false);
    assert!(pt_conf(&dir).contains("disable_middle_paste=1\n"));
    // Sliders write once they rest.
    page.tp_speed.set_value(0.5);
    page.mouse_speed.set_value(-0.25);
    page.tp_scroll_speed.set_value(1.5);
    page.mouse_scroll_speed.set_value(2.0);
    crate::pointer_page::flush(&page);
    let conf = pt_conf(&dir);
    assert!(conf.contains("trackpad_accel_speed=0.50\n"), "{conf}");
    assert!(conf.contains("mouse_accel_speed=-0.25\n"), "{conf}");
    assert!(conf.contains("trackpad_scroll_factor=1.50\n"), "{conf}");
    assert!(conf.contains("axis_scroll_factor=2.00\n"), "{conf}");
    // Read back as the page shows it next time.
    crate::pointer_page::load(&page);
    assert!(!page.tap.is_active());
    assert_eq!(page.tp_mode.selected(), 2);
    assert!((page.tp_speed.value() - 0.5).abs() < 1e-9);
    assert!(!page.middle_paste.is_active());
}

#[gtk::test]
fn the_mouse_page_shows_only_what_is_plugged_in() {
    let (ui, dir) = pt_window("pt-sections", Some(PT_DEVICES));
    let page = ui.mouse.clone();
    assert!(page.touchpad_group.is_visible());
    assert!(page.gestures_group.is_visible());
    assert!(page.mouse_group.is_visible());
    // One mouse listed: the touchpad's twin and the keyboard aren't mice.
    let names: Vec<String> = page.mice.borrow().iter().map(|m| m.name.clone()).collect();
    assert_eq!(names, vec!["Logitech USB Optical Mouse".to_string()]);
    // The mouse unplugged: no Mouse section.
    let no_mouse = PT_DEVICES.replace(
        "{\"name\":\"Logitech USB Optical Mouse\",\"types\":[\"pointer\"],\"vendor\":1133,\"product\":49228},\n",
        "",
    );
    std::fs::write(dir.join("devices.json"), &no_mouse).unwrap();
    crate::pointer_page::refresh_devices(&page);
    assert!(page.touchpad_group.is_visible());
    assert!(!page.mouse_group.is_visible());
    assert!(!page.mice_group.is_visible());
    // A desktop: a mouse, no touchpad.
    std::fs::write(
        dir.join("devices.json"),
        r#"{"devices":[{"name":"Razer Naga","types":["pointer"],"vendor":5426,"product":1},{"name":"keyd virtual pointer","types":["pointer"],"vendor":4012,"product":4012}]}"#,
    )
    .unwrap();
    crate::pointer_page::refresh_devices(&page);
    assert!(!page.touchpad_group.is_visible());
    assert!(!page.gestures_group.is_visible());
    assert!(page.mouse_group.is_visible());
    let titles: Vec<String> = page
        .mice
        .borrow()
        .iter()
        .map(|m| m.row.title().to_string())
        .collect();
    assert_eq!(
        titles,
        vec![
            "Razer Naga".to_string(),
            "Mice that keyd handles (keyd virtual pointer)".to_string()
        ]
    );
    // Nothing to point with.
    std::fs::write(
        dir.join("devices.json"),
        r#"{"devices":[{"name":"kbd","types":["keyboard"]}]}"#,
    )
    .unwrap();
    crate::pointer_page::refresh_devices(&page);
    assert!(!page.touchpad_group.is_visible() && !page.mouse_group.is_visible());
    assert_eq!(page.status.label(), "No mouse or touchpad is connected.");
    // The list can't be read: everything shows.
    std::fs::remove_file(dir.join("devices.json")).unwrap();
    crate::pointer_page::refresh_devices(&page);
    assert!(page.touchpad_group.is_visible() && page.mouse_group.is_visible());
    assert!(!page.status.is_visible());
}

#[gtk::test]
fn a_mouse_gets_its_own_speed_and_acceleration() {
    let (ui, dir) = pt_window("pt-rule", Some(PT_DEVICES));
    let page = ui.mouse.clone();
    let row = page.mice.borrow()[0].row.clone();
    assert!(!row.enables_expansion());
    assert_eq!(row.subtitle(), "Follows the Mouse settings");
    row.set_enable_expansion(true);
    assert!(
        pt_conf(&dir).contains(
            "device_rule=name:Logitech USB Optical Mouse,accel_profile:2,accel_speed:0.00\n"
        ),
        "{}",
        pt_conf(&dir)
    );
    let (speed, accel) = {
        let m = &page.mice.borrow()[0];
        (m.speed.clone(), m.accel.clone())
    };
    accel.set_active(false);
    speed.set_value(-0.5);
    crate::pointer_page::flush(&page);
    assert!(
        pt_conf(&dir).contains(
            "device_rule=name:Logitech USB Optical Mouse,accel_profile:1,accel_speed:-0.50\n"
        ),
        "{}",
        pt_conf(&dir)
    );
    // The Mouse settings stay as they were.
    assert!(pt_conf(&dir).contains("mouse_accel_profile=2\n"));
    // Read back, then back to the Mouse settings.
    crate::pointer_page::load(&page);
    let row = page.mice.borrow()[0].row.clone();
    assert!(row.enables_expansion());
    assert_eq!(row.subtitle(), "Its own speed and acceleration");
    row.set_enable_expansion(false);
    assert!(!pt_conf(&dir).contains("device_rule"));
}

#[gtk::test]
fn a_swipe_changed_and_back() {
    let (ui, dir) = pt_window("pt-swipe", Some(PT_DEVICES));
    let page = ui.mouse.clone();
    let swipes = page
        .swipes
        .borrow()
        .iter()
        .map(|s| s.row.clone())
        .collect::<Vec<_>>();
    assert_eq!(swipes.len(), 8);
    let up = page
        .swipes
        .borrow()
        .iter()
        .find(|s| s.swipe.key == "4 up")
        .map(|s| (s.row.clone(), s.choices.clone()))
        .unwrap();
    assert_eq!(up.0.title(), "Swipe four fingers up");
    assert_eq!(
        up.1[up.0.selected() as usize].as_deref(),
        Some("enteroverview")
    );
    // Nothing.
    up.0.set_selected(0);
    assert!(!sc_conf(&dir).contains(",up,4,"), "{}", sc_conf(&dir));
    // The launcher.
    let launcher =
        up.1.iter()
            .position(|c| c.as_deref() == Some("spawn,noctalia msg panel-toggle launcher"))
            .unwrap();
    up.0.set_selected(launcher as u32);
    assert!(
        sc_conf(&dir).contains("gesturebind=NONE,up,4,spawn,noctalia msg panel-toggle launcher\n"),
        "{}",
        sc_conf(&dir)
    );
    // Back to what it did: no changes left.
    let back =
        up.1.iter()
            .position(|c| c.as_deref() == Some("enteroverview"))
            .unwrap();
    up.0.set_selected(back as u32);
    assert!(sc_conf(&dir).contains("gesturebind=NONE,up,4,enteroverview\n"));
    let changes = std::fs::read_to_string(dir.join("shortcuts.json")).unwrap();
    assert!(!changes.contains("gesturebind"), "{changes}");
}

#[gtk::test]
fn the_try_area_says_what_it_got() {
    let (ui, _) = pt_window("pt-try", Some(PT_DEVICES));
    let page = ui.mouse.clone();
    crate::pointer_page::tried_click(&page, 1, 1);
    assert_eq!(page.try_label.label(), "Left click");
    crate::pointer_page::tried_click(&page, 1, 2);
    assert_eq!(page.try_label.label(), "Double click");
    crate::pointer_page::tried_click(&page, 3, 1);
    assert_eq!(page.try_label.label(), "Right click");
    crate::pointer_page::tried_click(&page, 2, 1);
    assert_eq!(page.try_label.label(), "Middle click");
    for _ in 0..3 {
        crate::pointer_page::tried_scroll(&page, 0.0, 1.0, true);
    }
    assert_eq!(page.try_label.label(), "Scrolled down 3");
    crate::pointer_page::tried_scroll(&page, 0.0, -1.0, true);
    assert_eq!(page.try_label.label(), "Scrolled up 1");
    crate::pointer_page::tried_scroll(&page, 0.0, 0.4, false);
    assert_eq!(page.try_label.label(), "Scrolled down");
}

#[gtk::test]
fn a_mouse_binding_is_changed_with_a_click_or_a_scroll() {
    let (_ui, dir, page) = sc_window("sc-mouse");
    // Move the window: Alt+drag → Super+drag.
    find_button(
        page.nav_page.upcast_ref(),
        "sc-edit-moveresize,curmove@ALT,btn_left",
    )
    .unwrap()
    .emit_clicked();
    settle("the capture dialog", || page.capture.borrow().is_some());
    let cap = page.capture.borrow().clone().unwrap();
    assert!(
        cap.prompt.label().contains("click the mouse button"),
        "{}",
        cap.prompt.label()
    );
    // A plain left click would be taken from every app: refused.
    crate::shortcuts_page::mouse_pressed(&page, &cap, combo("", "btn_left"));
    assert!(
        cap.prompt
            .label()
            .starts_with("Hold a key like Super or Alt")
    );
    assert!(page.capture.borrow().is_some());
    crate::shortcuts_page::mouse_pressed(&page, &cap, combo("SUPER", "btn_left"));
    settle("closed", || page.capture.borrow().is_none());
    let conf = sc_conf(&dir);
    assert!(
        conf.contains("mousebind=SUPER,btn_left,moveresize,curmove\n"),
        "{conf}"
    );
    assert!(!conf.contains("mousebind=ALT,btn_left"), "{conf}");
    // Super+scroll up → Alt+scroll up.
    find_button(
        page.nav_page.upcast_ref(),
        "sc-edit-viewtoleft_have_client@SUPER,UP",
    )
    .unwrap()
    .emit_clicked();
    settle("the capture dialog", || page.capture.borrow().is_some());
    let cap = page.capture.borrow().clone().unwrap();
    assert!(cap.prompt.label().contains("and scroll"));
    crate::shortcuts_page::mouse_pressed(&page, &cap, combo("ALT", "UP"));
    settle("closed", || page.capture.borrow().is_none());
    let conf = sc_conf(&dir);
    assert!(
        conf.contains("axisbind=ALT,UP,viewtoleft_have_client\n"),
        "{conf}"
    );
    // A swipe: no edit button, and where to change it.
    let (_, row) = page
        .rows
        .borrow()
        .iter()
        .find(|(r, _)| r.action == "enteroverview")
        .cloned()
        .unwrap();
    assert_eq!(
        row.subtitle().as_deref(),
        Some("Change it in Mouse & touchpad")
    );
}

// M9: Settings → Power.

fn pw_window(
    name: &str,
    state: &gm_core::power::PowerState,
    idle: Option<&gm_core::power::Idle>,
) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    std::fs::write(
        dir.join("power-state.json"),
        serde_json::to_string(state).unwrap(),
    )
    .unwrap();
    if let Some(i) = idle {
        std::fs::write(
            dir.join("noctalia-idle.json"),
            serde_json::to_string(i).unwrap(),
        )
        .unwrap();
    }
    window::show_power(&ui);
    spin();
    crate::power_page::refresh(&ui.power);
    (ui, dir)
}

fn pw_state(dir: &std::path::Path) -> gm_core::power::PowerState {
    serde_json::from_str(&std::fs::read_to_string(dir.join("power-state.json")).unwrap()).unwrap()
}

fn combo_words(c: &adw::ComboRow) -> Vec<String> {
    let m = c.model().unwrap();
    (0..m.n_items())
        .map(|i| {
            m.item(i)
                .and_downcast::<gtk::StringObject>()
                .unwrap()
                .string()
                .to_string()
        })
        .collect()
}

fn combo_now(c: &adw::ComboRow) -> String {
    combo_words(c)[c.selected() as usize].clone()
}

fn pick_words(c: &adw::ComboRow, words: &str) {
    let i = combo_words(c)
        .iter()
        .position(|w| w == words)
        .unwrap_or_else(|| panic!("no {words}"));
    c.set_selected(i as u32);
}

#[gtk::test]
fn the_power_page_on_a_laptop() {
    let idle = gm_core::power::Idle {
        screen_off: Some(270),
        lock: Some(301),
        sleep: None,
    };
    let (ui, dir) = pw_window("pw-laptop", &gm_core::power::testing::laptop(), Some(&idle));
    let page = ui.power.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.power_row.clone()));
    // The battery.
    assert!(page.battery_group.is_visible());
    assert_eq!(
        page.level_row.subtitle().as_deref(),
        Some("On battery, 4 hours 50 minutes left")
    );
    assert_eq!(
        page.health_row.subtitle().as_deref(),
        Some("Holds 85 % of the charge it held when new, after 148 charge cycles")
    );
    assert!(page.limit.is_visible());
    assert_eq!(
        page.limit.subtitle().as_deref(),
        Some("Stop charging at 80 %, start again below 75 %")
    );
    assert!(!page.limit.is_active());
    // The charge limit, at once.
    page.limit.set_active(true);
    assert!(pw_state(&dir).battery.unwrap().limit_on);
    assert!(page.limit.is_active());
    // The power modes, in their order; the one in use checked.
    let modes: Vec<String> = page
        .mode_rows
        .borrow()
        .iter()
        .map(|(m, ..)| m.clone())
        .collect();
    assert_eq!(modes, vec!["power-saver", "balanced", "performance"]);
    let check = |m: &str| {
        page.mode_rows
            .borrow()
            .iter()
            .find(|(x, ..)| x == m)
            .map(|(_, _, c)| c.clone())
            .unwrap()
    };
    assert!(check("power-saver").is_active());
    check("balanced").set_active(true);
    assert_eq!(pw_state(&dir).active_mode, "balanced");
    assert!(check("balanced").is_active() && !check("power-saver").is_active());
    // Changed elsewhere (Noctalia's bar): the page follows when it reads again.
    let mut s = pw_state(&dir);
    s.active_mode = "performance".into();
    s.degraded = "high-operating-temperature".into();
    std::fs::write(
        dir.join("power-state.json"),
        serde_json::to_string(&s).unwrap(),
    )
    .unwrap();
    crate::power_page::refresh(&page);
    assert!(check("performance").is_active());
    assert_eq!(
        page.mode_group.description().as_deref(),
        Some("Performance is held back while the computer is hot.")
    );
    // The lid and the power button: what logind says.
    assert!(page.lid_group.is_visible());
    assert_eq!(combo_now(&page.lid_battery), "Sleep, then hibernate");
    assert_eq!(combo_now(&page.lid_plugged), "Sleep, then hibernate");
    assert!(page.delay.is_visible());
    assert_eq!(combo_now(&page.delay), "90 minutes");
    assert_eq!(combo_now(&page.key), "Power off");
    assert_eq!(combo_words(&page.key).len(), 5);
    // Idle: Noctalia's, shown in words, with its settings a click away.
    let subs: Vec<String> = page
        .idle_rows
        .iter()
        .map(|r| r.subtitle().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        subs,
        vec![
            "After 4 minutes 30 seconds",
            "After 5 minutes 1 second",
            "Off"
        ]
    );
    page.idle_open.emit_by_name::<()>("activated", &[]);
    assert_eq!(
        std::fs::read_to_string(dir.join("noctalia-opened")).unwrap(),
        "power"
    );
    // Nothing went to gimbald.
    assert!(ui.apps.last_outcome.borrow().is_none());
    assert!(!dir.join("power.json").exists());
}

#[gtk::test]
fn the_lid_and_the_power_button_go_to_gimbald() {
    let (ui, dir) = pw_window("pw-gimbald", &gm_core::power::testing::laptop(), None);
    let page = ui.power.clone();
    let read = || {
        gm_core::power::PowerFile::parse(&std::fs::read_to_string(dir.join("power.json")).unwrap())
            .unwrap()
    };
    // The lid on battery: sleep only.
    pick_words(&page.lid_battery, "Sleep");
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(read().lid, gm_core::power::LidAction::Suspend);
    assert_eq!(
        read().lid_plugged_in,
        gm_core::power::LidAction::SuspendThenHibernate
    );
    assert_eq!(pw_state(&dir).lid, "suspend");
    assert_eq!(combo_now(&page.lid_battery), "Sleep");
    assert!(page.delay.is_visible(), "plugged in still hibernates");
    // The delay.
    ui.apps.last_outcome.replace(None);
    pick_words(&page.delay, "3 hours");
    assert!(finish(&ui).ok);
    assert_eq!(read().hibernate_delay_minutes, 180);
    assert_eq!(combo_now(&page.delay), "3 hours");
    // Plugged in: do nothing; nothing hibernates now, so no delay.
    ui.apps.last_outcome.replace(None);
    pick_words(&page.lid_plugged, "Do nothing");
    assert!(finish(&ui).ok);
    assert!(!page.delay.is_visible());
    // The power button: the menu (logind ignores the key; power.json says
    // which "ignore" it is).
    ui.apps.last_outcome.replace(None);
    pick_words(&page.key, "Show the power menu");
    let o = finish(&ui);
    assert!(o.ok);
    assert!(
        o.message.contains("the power button: Show the power menu"),
        "{}",
        o.message
    );
    assert_eq!(pw_state(&dir).power_key, "ignore");
    assert_eq!(combo_now(&page.key), "Show the power menu");
    // A failure: the page shows what's in effect again.
    std::fs::write(
        dir.join("power-fails"),
        "Couldn't change the power settings. Nothing was changed.",
    )
    .unwrap();
    ui.apps.last_outcome.replace(None);
    pick_words(&page.key, "Do nothing");
    let o = finish(&ui);
    assert!(!o.ok);
    assert_eq!(combo_now(&page.key), "Show the power menu");
    assert!(page.status.has_css_class("error"));
    assert!(
        page.status
            .label()
            .starts_with("Couldn't change the power settings")
    );
}

#[gtk::test]
fn the_power_page_on_a_desktop() {
    let (ui, _) = pw_window("pw-desktop", &gm_core::power::testing::desktop(), None);
    let page = ui.power.clone();
    assert!(!page.battery_group.is_visible());
    assert!(!page.lid_group.is_visible());
    assert!(page.mode_group.is_visible());
    assert_eq!(page.mode_rows.borrow().len(), 2);
    // No hibernation here: not offered.
    assert_eq!(
        combo_words(&page.key),
        vec!["Power off", "Sleep", "Show the power menu", "Do nothing"]
    );
    // Another shell (no Noctalia): idle is the shell's.
    assert!(page.idle_rows.iter().all(|r| !r.is_visible()));
    assert!(!page.idle_open.is_visible());
    assert_eq!(
        page.idle_group.description().as_deref(),
        Some("Your desktop shell decides what happens when the computer is idle.")
    );
}

// M10: Settings → Network.

fn net_overview() -> gm_core::vpn::Overview {
    use gm_core::vpn::*;
    Overview {
        wired: vec![Wired {
            device: "/dev/1".into(),
            interface: "enp0s1".into(),
            carrier: true,
            connection: "Wired connection 1".into(),
            settings: "/set/1".into(),
            state: State::On,
        }],
        vpns: vec![
            Vpn {
                path: "/set/2".into(),
                name: "Mullvad Sweden".into(),
                conn_type: "wireguard".into(),
                state: State::On,
                active: Some("/act/2".into()),
                ..Vpn::default()
            },
            Vpn {
                path: "/set/3".into(),
                name: "School".into(),
                conn_type: "vpn".into(),
                service: LIBRESWAN.into(),
                ..Vpn::default()
            },
        ],
        wifi: Some(InUse {
            name: "Smores".into(),
            device: "/dev/2".into(),
            settings: "/set/4".into(),
        }),
    }
}

fn net_window(name: &str, tailscale: Option<&str>) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    std::fs::write(
        dir.join("network.json"),
        serde_json::to_string(&net_overview()).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("network-details.json"),
        serde_json::to_string(&gm_core::ipconfig::Details {
            interface: "enp0s1".into(),
            ip4: vec!["10.0.2.15/24".into()],
            router: "10.0.2.2".into(),
            speed: 1000,
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    if let Some(t) = tailscale {
        std::fs::write(dir.join("tailscale.json"), t).unwrap();
    }
    window::show_network(&ui);
    spin();
    crate::network_page::refresh(&ui.network);
    (ui, dir)
}

fn net_calls(dir: &std::path::Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap_or_default()
}

fn net_overview_now(dir: &std::path::Path) -> gm_core::vpn::Overview {
    serde_json::from_str(&std::fs::read_to_string(dir.join("network.json")).unwrap()).unwrap()
}

#[gtk::test]
fn the_network_page_lists_connections_and_vpns() {
    let (ui, dir) = net_window("net-list", None);
    let page = ui.network.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.network_row.clone()));
    let conns: Vec<(String, String)> = page
        .conn_rows
        .borrow()
        .iter()
        .map(|r| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert_eq!(
        conns,
        vec![
            (
                "Wired".to_string(),
                "Connected · Wired connection 1".to_string()
            ),
            ("Wi-Fi".to_string(), "Connected · Smores".to_string())
        ]
    );
    let vpns: Vec<(String, String, bool)> = page
        .vpn_rows
        .borrow()
        .iter()
        .map(|(_, r, s)| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
                s.is_active(),
            )
        })
        .collect();
    assert_eq!(
        vpns,
        vec![
            (
                "Mullvad Sweden".into(),
                "WireGuard · Connected".into(),
                true
            ),
            ("School".into(), "IPsec".into(), false)
        ]
    );
    // A VPN off, another on.
    let sw = page.vpn_rows.borrow()[0].2.clone();
    sw.set_active(false);
    assert!(net_calls(&dir, "network-calls").contains("down /set/2"));
    assert_eq!(
        net_overview_now(&dir).vpns[0].state,
        gm_core::vpn::State::Off
    );
    let sw = page.vpn_rows.borrow()[1].2.clone();
    sw.set_active(true);
    assert!(net_calls(&dir, "network-calls").contains("up /set/3"));
    // Tailscale isn't installed: no section.
    assert!(!page.ts_group.is_visible());
}

#[gtk::test]
fn details_and_a_manual_address() {
    let (ui, dir) = net_window("net-ip", None);
    let page = ui.network.clone();
    find_button(page.root.upcast_ref(), "net-wired-0-details")
        .unwrap()
        .emit_clicked();
    settle("the details", || page.details.borrow().is_some());
    let dd = page.details.borrow().clone().unwrap();
    assert!(dd.all_traffic.is_none(), "not a VPN");
    // Automatic now.
    assert_eq!(dd.method.selected(), 0);
    assert!(!dd.address.is_visible());
    dd.method.set_selected(1);
    assert!(dd.address.is_visible());
    dd.address.set_text("192.168.1.50");
    crate::network_page::save_ip(&page, &dd);
    assert_eq!(
        dd.message.label(),
        "The address looks like 192.168.1.50/24."
    );
    dd.address.set_text("192.168.1.50/24");
    dd.router.set_text("192.168.1.1");
    dd.dns.set_text("1.1.1.1, 9.9.9.9");
    crate::network_page::save_ip(&page, &dd);
    let saved: std::collections::HashMap<String, gm_core::ipconfig::Ip4> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("network-ip4.json")).unwrap())
            .unwrap();
    assert_eq!(
        saved["/set/1"],
        gm_core::ipconfig::Ip4 {
            manual: true,
            address: "192.168.1.50/24".into(),
            router: "192.168.1.1".into(),
            dns: vec!["1.1.1.1".into(), "9.9.9.9".into()],
        }
    );
    // The Wi-Fi network in use has Details too (M1's gap).
    assert!(find_button(page.root.upcast_ref(), "net-wifi-details").is_some());
}

#[gtk::test]
fn a_vpns_own_settings_and_forget() {
    let (ui, dir) = net_window("net-vpn", None);
    let page = ui.network.clone();
    find_button(page.root.upcast_ref(), "net-vpn-0-details")
        .unwrap()
        .emit_clicked();
    settle("the details", || page.details.borrow().is_some());
    let dd = page.details.borrow().clone().unwrap();
    let at = dd.all_traffic.clone().unwrap();
    assert!(at.is_active());
    at.set_active(false);
    assert!(net_overview_now(&dir).vpns[0].only_own_networks);
    dd.forget
        .clone()
        .unwrap()
        .emit_by_name::<()>("activated", &[]);
    assert!(net_calls(&dir, "network-calls").contains("delete /set/2"));
    assert_eq!(net_overview_now(&dir).vpns.len(), 1);
}

#[gtk::test]
fn adding_vpns_by_typing_and_from_files() {
    let (ui, dir) = net_window("net-add", None);
    let page = ui.network.clone();
    page.add_vpn.emit_by_name::<()>("activated", &[]);
    settle("the dialog", || page.adding.borrow().is_some());
    let a = page.adding.borrow().clone().unwrap();
    // IPsec like FIT's: the group name is needed for aggressive mode.
    a.name.set_text("School");
    a.gateway.set_text("vpn.school.edu");
    a.user.set_text("ada");
    a.group_key.set_text("group-secret");
    crate::network_page::add_typed(&page, &a);
    assert_eq!(
        a.message.label(),
        "Aggressive mode needs the group name the gateway expects."
    );
    a.group.set_text("students");
    crate::network_page::add_typed(&page, &a);
    let calls = net_calls(&dir, "network-calls");
    assert!(calls.contains("add IPsec School"), "{calls}");
    assert!(calls.contains("\"leftid\": \"@students\""), "{calls}");
    assert!(
        calls.contains("\"xauthpassword-flags\": \"2\""),
        "asked every time: {calls}"
    );
    assert!(!calls.contains("group-secret"), "no secret in the record");
    assert_eq!(a.group_key.text(), "", "cleared");
    assert!(page.adding.borrow().is_none(), "closed");
    assert_eq!(net_overview_now(&dir).vpns.last().unwrap().name, "School");
    // OpenConnect.
    page.add_vpn.emit_by_name::<()>("activated", &[]);
    settle("the dialog", || page.adding.borrow().is_some());
    let a = page.adding.borrow().clone().unwrap();
    a.kind.set_selected(1);
    assert!(a.oc_group.is_visible() && !a.ipsec_group.is_visible());
    a.name.set_text("Work");
    a.gateway.set_text("vpn.company.com");
    a.protocol.set_selected(1);
    crate::network_page::add_typed(&page, &a);
    assert!(net_calls(&dir, "network-calls").contains("\"protocol\": \"fortinet\""));
    // A WireGuard file.
    let key = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    let conf = dir.join("Mullvad Sweden 2.conf");
    std::fs::write(
        &conf,
        format!("[Interface]\nPrivateKey = {key}\nAddress = 10.64.1.2/32\n[Peer]\nPublicKey = xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=\nAllowedIPs = 0.0.0.0/0\nEndpoint = 185.65.134.1:51820\n"),
    )
    .unwrap();
    crate::network_page::add_file(&page, &conf);
    let calls = net_calls(&dir, "network-calls");
    assert!(calls.contains("add WireGuard Mullvad Sweden 2"), "{calls}");
    assert!(!calls.contains(key), "the key isn't recorded");
    // A file that isn't one.
    let bad = dir.join("broken.conf");
    std::fs::write(&bad, "[Interface]\nAddress = 10.0.0.2/24\n").unwrap();
    crate::network_page::add_file(&page, &bad);
    assert_eq!(
        page.status.label(),
        "The file has no private key, or it isn't one."
    );
    // OpenVPN: NetworkManager's own import, and what it says when it fails.
    std::fs::write(
        dir.join("openvpn-import-fails"),
        "NetworkManager couldn't import this OpenVPN file: missing ca",
    )
    .unwrap();
    let ovpn = dir.join("work.ovpn");
    std::fs::write(&ovpn, "client\n").unwrap();
    crate::network_page::add_file(&page, &ovpn);
    assert!(page.status.label().ends_with("missing ca"));
    std::fs::remove_file(dir.join("openvpn-import-fails")).unwrap();
    crate::network_page::add_file(&page, &ovpn);
    assert!(net_calls(&dir, "network-calls").contains("add OpenVPN work"));
}

#[gtk::test]
fn tailscale_signed_out_then_exit_nodes() {
    let (ui, dir) = net_window("net-ts", Some(gm_core::tailscale::testing::SIGNED_OUT));
    let page = ui.network.clone();
    assert!(page.ts_group.is_visible());
    assert_eq!(
        page.ts_on.subtitle().as_deref(),
        Some("Signed out · Sign in to turn it on")
    );
    assert!(!page.ts_on.is_sensitive());
    assert!(page.ts_sign_in.is_visible());
    assert!(!page.ts_exit.is_visible());
    // Tailscale already has a sign-in page: it opens, no second `up`.
    page.ts_sign_in.emit_by_name::<()>("activated", &[]);
    spin();
    assert_eq!(
        net_calls(&dir, "tailscale-calls"),
        "open https://login.tailscale.com/a/abc\n"
    );
    assert!(page.status.label().contains("opening in your browser"));
    // None yet: `up` starts the sign-in.
    std::fs::write(
        dir.join("tailscale.json"),
        gm_core::tailscale::testing::SIGNED_OUT.replace("https://login.tailscale.com/a/abc", ""),
    )
    .unwrap();
    crate::network_page::refresh(&page);
    page.ts_sign_in.emit_by_name::<()>("activated", &[]);
    spin();
    assert_eq!(
        net_calls(&dir, "tailscale-calls"),
        "open https://login.tailscale.com/a/abc\nup\n"
    );
    // Signed in, with Mullvad's servers.
    std::fs::write(
        dir.join("tailscale.json"),
        gm_core::tailscale::testing::STATUS,
    )
    .unwrap();
    std::fs::write(dir.join("tailscale-lan"), "false").unwrap();
    crate::network_page::refresh(&page);
    assert!(page.ts_on.is_active());
    assert_eq!(
        page.ts_on.subtitle().as_deref(),
        Some("Connected · framework · 100.64.0.1")
    );
    assert_eq!(
        page.ts_exit.subtitle().as_deref(),
        Some("Mullvad: Stockholm, Sweden")
    );
    assert!(page.ts_lan.is_visible() && !page.ts_lan.is_active());
    page.ts_lan.set_active(true);
    spin();
    assert!(net_calls(&dir, "tailscale-calls").contains("set --exit-node-allow-lan-access=true"));
    // The exit nodes: none, your devices, Mullvad by country and city.
    page.ts_exit.emit_by_name::<()>("activated", &[]);
    settle("the list", || page.exits.borrow().is_some());
    let d = page.exits.borrow().clone().unwrap();
    let list: gtk::Widget = d.list.clone().upcast();
    assert!(find_widget(&list, "net-exit-none").is_some());
    assert!(
        find_widget(&list, "net-exit-100.64.0.2").is_some(),
        "home-server"
    );
    assert!(find_widget(&list, "net-exit-country-US").is_some());
    d.search.set_text("new york");
    settle("the search", || {
        find_widget(&list, "net-exit-country-SE").is_none()
    });
    // A city: its best server.
    let nyc = find_widget(&list, "net-exit-100.70.1.1").unwrap();
    nyc.emit_by_name::<()>("activated", &[]);
    spin();
    assert!(net_calls(&dir, "tailscale-calls").contains("set --exit-node=100.70.1.1"));
    assert!(page.exits.borrow().is_none(), "closed");
    assert_eq!(
        page.ts_exit.subtitle().as_deref(),
        Some("Mullvad: New York, NY, USA")
    );
    assert!(page.ts_lan.is_active());
    crate::network_page::set_exit(&page, None);
    spin();
    assert!(net_calls(&dir, "tailscale-calls").ends_with("set --exit-node=\n"));
    assert_eq!(page.ts_exit.subtitle().as_deref(), Some("None"));
    assert!(!page.ts_lan.is_visible());
    // Off, then on again.
    page.ts_on.set_active(false);
    spin();
    assert!(net_calls(&dir, "tailscale-calls").ends_with("down\n"));
    assert_eq!(page.ts_on.subtitle().as_deref(), Some("Off"));
    page.ts_on.set_active(true);
    spin();
    assert!(net_calls(&dir, "tailscale-calls").ends_with("up\n"));
    // A refusal in words.
    std::fs::write(
        dir.join("tailscale-fails"),
        "Access denied: prefs write access denied",
    )
    .unwrap();
    page.ts_on.set_active(false);
    spin();
    let calls = net_calls(&dir, "tailscale-calls");
    assert!(calls.ends_with("down\n"), "{calls}");
    assert!(
        page.status.label().contains("operator"),
        "{}",
        page.status.label()
    );
    // The switch shows what Tailscale says: still on.
    assert!(page.ts_on.is_active());
}

// M35: exit nodes by region, a country's fastest server, the bar's tile.

fn exit_list(page: &Rc<crate::network_page::NetworkPage>) -> gtk::Widget {
    page.ts_exit.emit_by_name::<()>("activated", &[]);
    settle("the list", || page.exits.borrow().is_some());
    page.exits.borrow().clone().unwrap().list.clone().upcast()
}

fn region_names(list: &gtk::Widget) -> Vec<String> {
    let mut all = Vec::new();
    all_widgets(list, &mut all);
    all.iter()
        .map(|w| w.widget_name().to_string())
        .filter_map(|n| n.strip_prefix("net-exit-region-").map(str::to_string))
        .collect()
}

#[gtk::test]
fn exit_nodes_by_region_the_fastest_and_the_bar() {
    let (ui, dir) = net_window("net-exit-m35", Some(gm_core::exit_nodes::testing::STATUS));
    let page = ui.network.clone();
    std::fs::write(
        dir.join("ping-times.json"),
        r#"{"100.80.0.1": 30.2, "100.80.1.1": 12.4, "100.80.2.1": 40.0}"#,
    )
    .unwrap();
    // No Noctalia: no switch.
    assert!(page.ts_exit.is_visible());
    assert!(!page.ts_bar.is_visible());
    assert_eq!(
        page.ts_exit.subtitle().as_deref(),
        Some("Mullvad: Stockholm, Sweden")
    );

    // Regions in order; countries, not cities, until "Cities".
    let list = exit_list(&page);
    assert_eq!(region_names(&list), vec!["North America", "Europe"]);
    assert!(find_widget(&list, "net-exit-none").is_some());
    assert!(
        find_widget(&list, "net-exit-100.64.0.2").is_some(),
        "home-server"
    );
    let us = find_widget(&list, "net-exit-country-US")
        .and_downcast::<adw::ActionRow>()
        .unwrap();
    assert_eq!(us.subtitle().as_deref(), Some("4 states"));
    let se = find_widget(&list, "net-exit-country-SE")
        .and_downcast::<adw::ActionRow>()
        .unwrap();
    assert_eq!(se.subtitle().as_deref(), Some("In use: Stockholm"));
    assert!(find_widget(&list, "net-exit-country-US-FL").is_none());

    // The USA opens its states; it doesn't connect by itself.
    let before = net_calls(&dir, "tailscale-calls");
    us.emit_by_name::<()>("activated", &[]);
    settle("the states", || {
        find_widget(&list, "net-exit-country-US-TX").is_some()
    });
    assert_eq!(net_calls(&dir, "tailscale-calls"), before, "nothing set");
    for st in ["US-FL", "US-GA", "US-IL"] {
        assert!(
            find_widget(&list, &format!("net-exit-country-{st}")).is_some(),
            "{st}"
        );
    }
    let fl = find_widget(&list, "net-exit-country-US-FL")
        .and_downcast::<adw::ActionRow>()
        .unwrap();
    assert_eq!(fl.title().as_str(), "Florida");
    assert_eq!(fl.subtitle().as_deref(), Some("Miami, FL"));
    // One city: no "Choose a city"; Texas has two.
    assert!(find_widget(&list, "net-exit-cities-US-FL").is_none());
    assert!(find_widget(&list, "net-exit-100.80.3.1").is_none());
    let cities = find_widget(&list, "net-exit-cities-US-TX")
        .and_downcast::<gtk::ToggleButton>()
        .unwrap();
    cities.emit_clicked();
    assert!(cities.is_active());
    settle("Texas's cities", || {
        find_widget(&list, "net-exit-100.80.3.1").is_some()
    });
    assert!(
        find_widget(&list, "net-exit-100.80.4.1").is_some(),
        "Houston"
    );

    // A state: its own servers are timed, its fastest is used.
    let fl = find_widget(&list, "net-exit-country-US-FL")
        .and_downcast::<adw::ActionRow>()
        .unwrap();
    fl.emit_by_name::<()>("activated", &[]);
    assert!(
        find_widget(&list, "net-exit-finding").is_some(),
        "a spinner"
    );
    settle("the state's pick", || page.exits.borrow().is_none());
    spin();
    let calls = net_calls(&dir, "tailscale-calls");
    let new = &calls[before.len()..];
    assert_eq!(
        new, "ping 100.80.0.1\nping 100.80.0.2\nset --exit-node=100.80.0.1\n",
        "Florida's servers only"
    );
    assert_eq!(
        page.ts_exit.subtitle().as_deref(),
        Some("Mullvad: Miami, FL, USA · 30 ms")
    );

    // "Fastest anywhere in the USA": the whole country.
    let list = exit_list(&page);
    find_widget(&list, "net-exit-country-US")
        .unwrap()
        .emit_by_name::<()>("activated", &[]);
    settle("the states", || {
        find_widget(&list, "net-exit-fastest-US").is_some()
    });
    let anywhere = find_widget(&list, "net-exit-fastest-US")
        .and_downcast::<adw::ActionRow>()
        .unwrap();
    assert_eq!(anywhere.title().as_str(), "Fastest anywhere in the USA");
    anywhere.emit_by_name::<()>("activated", &[]);
    settle("the pick", || page.exits.borrow().is_none());
    spin();
    let calls = net_calls(&dir, "tailscale-calls");
    for ip in [
        "100.80.0.1",
        "100.80.0.2",
        "100.80.1.1",
        "100.80.2.1",
        "100.80.3.1",
        "100.80.4.1",
    ] {
        assert!(calls.contains(&format!("ping {ip}\n")), "{calls}");
    }
    assert!(!calls.contains("ping 100.80.2.2"), "offline: {calls}");
    assert!(
        !calls.contains("ping 100.64.0.2"),
        "your own device: {calls}"
    );
    assert!(calls.ends_with("set --exit-node=100.80.1.1\n"), "{calls}");
    assert_eq!(
        page.ts_exit.subtitle().as_deref(),
        Some("Mullvad: Atlanta, GA, USA · 12 ms")
    );

    // Nothing answers: the city nearest the server Tailscale suggests.
    std::fs::remove_file(dir.join("ping-times.json")).unwrap();
    std::fs::write(
        dir.join("tailscale-suggest"),
        "Suggested exit node: us-mia-wg-002.mullvad.ts.net.\n",
    )
    .unwrap();
    crate::network_page::find_fastest(&page, "US");
    settle("the nearest", || page.finding.borrow().is_none());
    spin();
    assert!(net_calls(&dir, "tailscale-calls").ends_with("set --exit-node=100.80.0.1\n"));
    assert_eq!(
        page.ts_exit.subtitle().as_deref(),
        Some("Mullvad: Miami, FL, USA (couldn't time the servers; used the nearest city)")
    );
    // No suggestion either: Tailscale's ranking (Chicago).
    std::fs::remove_file(dir.join("tailscale-suggest")).unwrap();
    crate::network_page::find_fastest(&page, "US");
    settle("the ranking", || page.finding.borrow().is_none());
    spin();
    assert!(net_calls(&dir, "tailscale-calls").ends_with("set --exit-node=100.80.2.1\n"));
    assert_eq!(
        page.ts_exit.subtitle().as_deref(),
        Some("Mullvad: Chicago, IL, USA (couldn't time the servers; used Tailscale's ranking)")
    );

    // A country with no servers: said in the list, nothing set.
    let list = exit_list(&page);
    let before = net_calls(&dir, "tailscale-calls");
    crate::network_page::find_fastest(&page, "FR");
    settle("the refusal", || page.finding.borrow().is_none());
    spin();
    let d = page.exits.borrow().clone().unwrap();
    assert!(d.message.is_visible());
    assert!(
        d.message.label().contains("no servers"),
        "{}",
        d.message.label()
    );
    assert_eq!(net_calls(&dir, "tailscale-calls"), before);
    // The search still finds a city.
    d.search.set_text("atlanta");
    settle("the search", || {
        find_widget(&list, "net-exit-country-SE").is_none()
    });
    assert!(find_widget(&list, "net-exit-100.80.1.1").is_some());
    assert!(
        find_widget(&list, "net-exit-100.80.0.1").is_none(),
        "not Miami"
    );
    assert!(
        find_widget(&list, "net-exit-country-US-GA").is_some(),
        "its state"
    );
    // A state by name.
    d.search.set_text("texas");
    settle("Texas", || {
        find_widget(&list, "net-exit-100.80.3.1").is_some()
    });
    assert!(find_widget(&list, "net-exit-100.80.4.1").is_some());
    assert!(find_widget(&list, "net-exit-country-US-GA").is_none());
    d.dialog.close();
    spin();

    // The bar's switch, with Noctalia running.
    std::fs::write(dir.join("noctalia-bar"), "false").unwrap();
    crate::network_page::refresh(&page);
    assert!(page.ts_bar.is_visible() && !page.ts_bar.is_active());
    page.ts_bar.set_active(true);
    spin();
    assert_eq!(net_calls(&dir, "noctalia-calls"), "on\n");
    assert!(page.ts_bar.is_active());
    page.ts_bar.set_active(false);
    spin();
    assert_eq!(net_calls(&dir, "noctalia-calls"), "on\noff\n");
    std::fs::write(dir.join("noctalia-fails"), "error: no running instance").unwrap();
    page.ts_bar.set_active(true);
    spin();
    assert!(
        page.status
            .label()
            .starts_with("The top bar didn't take the change."),
        "{}",
        page.status.label()
    );
    assert!(!page.ts_bar.is_active(), "shows what Noctalia has");
    // Tailscale off: no switch.
    let off = std::fs::read_to_string(dir.join("tailscale.json"))
        .unwrap()
        .replace("\"Running\"", "\"Stopped\"");
    std::fs::write(dir.join("tailscale.json"), off).unwrap();
    crate::network_page::refresh(&page);
    assert!(!page.ts_bar.is_visible());
    assert!(!page.ts_exit.is_visible());
}

#[gtk::test]
fn the_bar_tile_opens_the_exit_node_list() {
    let (ui, _dir) = net_window("net-exit-open", Some(gm_core::exit_nodes::testing::STATUS));
    crate::window::show_exit_nodes(&ui);
    settle("the list", || ui.network.exits.borrow().is_some());
    let d = ui.network.exits.borrow().clone().unwrap();
    assert!(find_widget(&d.list.clone().upcast(), "net-exit-country-US").is_some());
}

// M11: Settings → Users.

fn us_window(name: &str, reader: Option<&[&str]>) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    let accounts = vec![
        gm_core::users::Account {
            username: "kyle".into(),
            name: "Kyle".into(),
            admin: true,
            main: true,
            logged_in: true,
        },
        gm_core::users::Account {
            username: "ada".into(),
            name: "Ada".into(),
            admin: false,
            main: false,
            logged_in: true,
        },
    ];
    std::fs::write(
        dir.join("accounts.json"),
        serde_json::to_string(&accounts).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("me"), "kyle").unwrap();
    std::fs::write(dir.join("passwd-current"), "old-Pass-1").unwrap();
    if let Some(f) = reader {
        let r = crate::users_page::FakeReader {
            fingers: f.iter().map(|s| s.to_string()).collect(),
        };
        std::fs::write(dir.join("fprint.json"), serde_json::to_string(&r).unwrap()).unwrap();
    }
    window::show_users(&ui);
    spin();
    crate::users_page::refresh(&ui.users);
    (ui, dir)
}

fn us_file(dir: &std::path::Path) -> gm_core::users::UsersFile {
    gm_core::users::UsersFile::parse(&std::fs::read_to_string(dir.join("users.json")).unwrap())
        .unwrap()
}

fn us_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("users-calls")).unwrap_or_default()
}

#[gtk::test]
fn you_your_name_and_automatic_login() {
    let (ui, dir) = us_window("us-you", None);
    let page = ui.users.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.users_row.clone()));
    assert_eq!(page.name.text(), "Kyle");
    assert!(!page.fp_group.is_visible(), "no reader");
    let others: Vec<(String, String)> = page
        .other_rows
        .borrow()
        .iter()
        .map(|(_, r)| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert_eq!(
        others,
        vec![(
            "Ada".to_string(),
            "Standard · ada · logged in now".to_string()
        )]
    );
    // Your name: through gimbald (NixOS would put the old one back).
    crate::users_page::set_name(&page, "Kyle C");
    assert!(finish(&ui).ok);
    assert_eq!(us_file(&dir).name.as_deref(), Some("Kyle C"));
    assert_eq!(page.name.text(), "Kyle C");
    ui.apps.last_outcome.replace(None);
    crate::users_page::set_name(&page, "Bad\"name");
    assert!(page.status.label().starts_with("Your name can't"));
    assert!(ui.apps.last_outcome.borrow().is_none());
    // Automatic login.
    page.autologin.set_active(true);
    assert!(finish(&ui).ok);
    assert_eq!(us_file(&dir).autologin.as_deref(), Some("kyle"));
    assert!(page.autologin.is_active());
    assert!(us_calls(&dir).contains("Automatic login: kyle"));
}

#[gtk::test]
fn someone_else_renaming_themselves() {
    // Seen in the build VM: a second person's "Your name" went to the main
    // account's name in users.json.
    let (ui, dir) = us_window("us-other-name", None);
    std::fs::write(
        dir.join("users.json"),
        r#"{"version":1,"name":"Kyle","people":[{"username":"bea","name":"Bea Test","admin":false}]}"#,
    )
    .unwrap();
    let mut accounts: Vec<gm_core::users::Account> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("accounts.json")).unwrap()).unwrap();
    accounts.push(gm_core::users::Account {
        username: "bea".into(),
        name: "Bea Test".into(),
        ..Default::default()
    });
    std::fs::write(
        dir.join("accounts.json"),
        serde_json::to_string(&accounts).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("me"), "bea").unwrap();
    let page = crate::users_page::build(ui.apps.clone());
    crate::users_page::refresh(&page);
    assert_eq!(page.name.text(), "Bea Test");
    crate::users_page::set_name(&page, "Bea Quinn");
    assert!(finish(&ui).ok);
    let f = us_file(&dir);
    assert_eq!(
        f.name.as_deref(),
        Some("Kyle"),
        "the main account's name stays"
    );
    assert_eq!(f.people[0].name, "Bea Quinn");
    assert!(us_calls(&dir).contains("Renamed Bea Test to Bea Quinn"));
    // Someone not added here (Ada) isn't renamed through users.json.
    std::fs::write(dir.join("me"), "ada").unwrap();
    let page = crate::users_page::build(ui.apps.clone());
    crate::users_page::refresh(&page);
    ui.apps.last_outcome.replace(None);
    crate::users_page::set_name(&page, "Ada L");
    assert!(page.status.label().starts_with("This account wasn't added"));
    assert!(ui.apps.last_outcome.borrow().is_none());
}

#[gtk::test]
fn changing_your_password() {
    let (ui, dir) = us_window("us-pw", None);
    let page = ui.users.clone();
    page.password.emit_by_name::<()>("activated", &[]);
    settle("the dialog", || page.pw_dialog.borrow().is_some());
    let d = page.pw_dialog.borrow().clone().unwrap();
    d.current.set_text("old-Pass-1");
    d.new.set_text("New-Pass-22");
    assert_eq!(d.strength.label(), "Good");
    d.again.set_text("New-Pass-23");
    crate::users_page::change_password(&page, &d);
    assert_eq!(d.message.label(), "The new passwords don't match.");
    d.new.set_text("short");
    d.again.set_text("short");
    crate::users_page::change_password(&page, &d);
    assert_eq!(d.message.label(), "Too short: use at least 8 characters");
    d.current.set_text("wrong-one-1");
    d.new.set_text("New-Pass-22");
    d.again.set_text("New-Pass-22");
    crate::users_page::change_password(&page, &d);
    assert_eq!(d.message.label(), "The current password isn't right.");
    assert_eq!(d.current.text(), "", "the fields are emptied once read");
    d.current.set_text("old-Pass-1");
    d.new.set_text("New-Pass-22");
    d.again.set_text("New-Pass-22");
    crate::users_page::change_password(&page, &d);
    settle("closed", || page.pw_dialog.borrow().is_none());
    assert_eq!(
        std::fs::read_to_string(dir.join("passwd-current")).unwrap(),
        "New-Pass-22"
    );
}

#[gtk::test]
fn adding_changing_and_removing_someone() {
    let (ui, dir) = us_window("us-people", None);
    let page = ui.users.clone();
    page.add.emit_by_name::<()>("activated", &[]);
    settle("the dialog", || page.add_dialog.borrow().is_some());
    let a = page.add_dialog.borrow().clone().unwrap();
    a.name.set_text("Bea Test");
    assert_eq!(a.username.text(), "bea", "made from the name");
    a.password.set_text("password12");
    a.again.set_text("password12");
    crate::users_page::add_person(&page, &a);
    assert_eq!(a.message.label(), "Too easy to guess");
    a.password.set_text("Start-Pass-77");
    a.again.set_text("Start-Pass-77");
    crate::users_page::add_person(&page, &a);
    assert!(finish(&ui).ok);
    let f = us_file(&dir);
    assert_eq!(f.people.len(), 1);
    assert_eq!(f.people[0].username, "bea");
    assert!(!f.people[0].admin);
    let calls = us_calls(&dir);
    assert!(calls.contains("Added Bea Test (standard)"), "{calls}");
    assert!(calls.contains("Set a password for bea"), "{calls}");
    assert!(
        !calls.contains("chooses a new password"),
        "no expired password: the greeter can't take a new one"
    );
    assert!(!calls.contains("Start-Pass-77"), "no password recorded");
    assert!(
        page.other_rows
            .borrow()
            .iter()
            .any(|(a, _)| a.username == "bea")
    );
    // Bea: administrator, a reset password, then removed with her files.
    let bea = page
        .accounts
        .borrow()
        .iter()
        .find(|a| a.username == "bea")
        .cloned()
        .unwrap();
    crate::users_page::show_person(&page, &bea);
    let d = page.person.borrow().clone().unwrap();
    ui.apps.last_outcome.replace(None);
    d.admin.set_active(true);
    assert!(finish(&ui).ok);
    assert!(us_file(&dir).people[0].admin);
    ui.apps.last_outcome.replace(None);
    d.new_password.set_text("Reset-Pass-9");
    crate::users_page::reset_password(&page, &d);
    assert!(finish(&ui).ok);
    assert!(
        us_calls(&dir)
            .lines()
            .last()
            .unwrap()
            .contains("Set a password for bea")
    );
    assert_eq!(
        d.message.label(),
        "Bea Test's password was reset. Tell them the new one."
    );
    ui.apps.last_outcome.replace(None);
    d.keep_files.set_active(false);
    crate::users_page::remove_person(&page, &d);
    assert!(finish(&ui).ok);
    let last = us_calls(&dir).lines().last().unwrap().to_string();
    assert_eq!(last, "Removed Bea Test; Deleted bea's files");
    assert!(us_file(&dir).people.is_empty());
    // Ada wasn't added here: Gimbal doesn't change or remove her, and she's
    // logged in, so she couldn't be removed anyway.
    let ada = page
        .accounts
        .borrow()
        .iter()
        .find(|a| a.username == "ada")
        .cloned()
        .unwrap();
    crate::users_page::show_person(&page, &ada);
    let d = page.person.borrow().clone().unwrap();
    assert!(!d.remove.is_sensitive());
    assert!(d.keep_files.subtitle().unwrap().contains("logged in"));
}

#[gtk::test]
fn fingerprints_added_and_removed() {
    let (ui, dir) = us_window("us-fp", Some(&[]));
    let page = ui.users.clone();
    assert!(page.fp_group.is_visible());
    assert!(!page.fp_remove.is_visible());
    page.fp_add.emit_by_name::<()>("activated", &[]);
    settle("the dialog", || page.enroll.borrow().is_some());
    let e = page.enroll.borrow().clone().unwrap();
    assert_eq!(e.finger, "right-index-finger");
    crate::users_page::enroll_step(&page, "enroll-stage-passed");
    assert_eq!(
        e.words.label(),
        "Good. Lift your finger and touch the sensor again."
    );
    crate::users_page::enroll_step(&page, "enroll-finger-not-centered");
    assert_eq!(
        e.words.label(),
        "Put your finger in the middle of the sensor."
    );
    crate::users_page::enroll_step(&page, "enroll-completed");
    assert_eq!(
        e.words.label(),
        "Done. This finger can unlock the computer."
    );
    let titles: Vec<String> = page
        .fp_rows
        .borrow()
        .iter()
        .map(|r| r.title().to_string())
        .collect();
    assert_eq!(titles, vec!["Right index finger"]);
    assert!(page.fp_remove.is_visible());
    page.fp_remove.emit_by_name::<()>("activated", &[]);
    assert!(page.fp_rows.borrow().is_empty());
    let r: crate::users_page::FakeReader =
        serde_json::from_str(&std::fs::read_to_string(dir.join("fprint.json")).unwrap()).unwrap();
    assert!(r.fingers.is_empty());
}

// M12: Settings → Time & language.

fn tm_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../gm-core/testdata");
    std::os::unix::fs::symlink(data.join("i18n"), dir.join("i18n")).unwrap();
    std::os::unix::fs::symlink(data.join("zoneinfo"), dir.join("zoneinfo")).unwrap();
    let state = gm_core::computer::TimeState {
        zone: "America/New_York".into(),
        ntp: true,
        synced: true,
        automatic: false,
    };
    std::fs::write(
        dir.join("time-state.json"),
        serde_json::to_string(&state).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("locale.conf"), "LANG=en_US.UTF-8\n").unwrap();
    std::fs::write(dir.join("hostname"), "kyle-framework\n").unwrap();
    window::show_time(&ui);
    spin();
    crate::time_page::refresh(&ui.time);
    (ui, dir)
}

fn tm_file(dir: &std::path::Path) -> gm_core::computer::ComputerFile {
    gm_core::computer::ComputerFile::parse(
        &std::fs::read_to_string(dir.join("computer.json")).unwrap(),
    )
    .unwrap()
}

fn tm_zone(dir: &std::path::Path) -> String {
    serde_json::from_str::<gm_core::computer::TimeState>(
        &std::fs::read_to_string(dir.join("time-state.json")).unwrap(),
    )
    .unwrap()
    .zone
}

#[gtk::test]
fn time_zone_picked_and_set_automatically() {
    let (ui, dir) = tm_window("tm-zone");
    let page = ui.time.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.time_row.clone()));
    let sub = page.zone_row.subtitle().unwrap_or_default();
    assert!(sub.starts_with("New York, United States · UTC"), "{sub}");
    assert!(page.zone_row.is_sensitive());
    assert!(!page.automatic.is_active());
    assert_eq!(
        page.clock_row.subtitle().as_deref(),
        Some("Set from the internet")
    );
    // The clock row: today in the formats in use.
    assert!(
        page.now_row.title().contains(" · "),
        "{}",
        page.now_row.title()
    );
    // The list, searched by country, by glibc's name for it, and by city.
    crate::time_page::show_zones(&page);
    let c = page.chooser.borrow().clone().unwrap();
    for (q, want) in [
        ("sweden", vec!["Europe/Stockholm"]),
        ("united kingdom", vec!["Europe/London"]),
        ("deutschland", vec!["Europe/Berlin", "Europe/Busingen"]),
        ("buenos", vec!["America/Argentina/Buenos_Aires"]),
    ] {
        c.search.set_text(q);
        settle(q, || c.shown() == want);
    }
    c.search.set_text("");
    settle("all again", || c.shown().len() == c.rows.len());
    // Picked: at once, no rebuild (timedated).
    crate::time_page::pick_zone(&page, "Europe/Paris");
    assert!(page.chooser.borrow().is_none(), "the list closes");
    assert_eq!(tm_zone(&dir), "Europe/Paris");
    let sub = page.zone_row.subtitle().unwrap_or_default();
    assert!(sub.starts_with("Paris, France · UTC"), "{sub}");
    assert!(ui.apps.last_outcome.borrow().is_none(), "no job");
    // Automatic: through gimbald; the zone can't be picked then.
    page.automatic.set_active(true);
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Time zone set automatically.");
    assert_eq!(tm_file(&dir).automatic_time_zone, Some(true));
    assert!(!page.zone_row.is_sensitive());
    assert!(
        page.zone_row
            .subtitle()
            .unwrap_or_default()
            .ends_with("set automatically")
    );
    ui.apps.last_outcome.replace(None);
    page.automatic.set_active(false);
    assert!(finish(&ui).ok);
    assert_eq!(tm_file(&dir).automatic_time_zone, Some(false));
    assert!(page.zone_row.is_sensitive());
}

#[gtk::test]
fn language_and_formats_with_their_preview() {
    let (ui, dir) = tm_window("tm-lang");
    let page = ui.time.clone();
    let sub = |r: &adw::ActionRow| r.subtitle().unwrap_or_default().to_string();
    assert_eq!(sub(&page.language_row), "American English (United States)");
    assert_eq!(sub(&page.formats_row), "American English (United States)");
    assert_eq!(sub(&page.preview[2]), "1,234,567.89");
    assert_eq!(sub(&page.preview[3]), "$1,234.56");
    assert_eq!(sub(&page.preview[4]), "Letter");
    assert!(sub(&page.preview[5]).starts_with("US"));
    assert_eq!(sub(&page.preview[6]), "Sunday");
    assert!(sub(&page.preview[1]).contains(['A', 'P']), "12-hour");
    assert!(!page.restart.is_visible());
    // Formats: by country.
    crate::time_page::show_locales(&page, true);
    let c = page.chooser.borrow().clone().unwrap();
    c.search.set_text("germany");
    settle("Germany", || c.shown() == vec!["de_DE"]);
    c.search.set_text("canada");
    settle("Canada", || c.shown().len() == 2);
    crate::time_page::pick_formats(&page, "de_DE");
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Formats: German (Germany). Apps use the new language and formats after the computer restarts."
    );
    assert_eq!(tm_file(&dir).formats.as_deref(), Some("de_DE.UTF-8"));
    assert_eq!(tm_file(&dir).language, None, "the language stays");
    assert_eq!(sub(&page.formats_row), "German (Germany)");
    assert_eq!(sub(&page.language_row), "American English (United States)");
    assert_eq!(sub(&page.preview[2]), "1.234.567,89");
    assert_eq!(sub(&page.preview[3]), "1.234,56\u{a0}€");
    assert_eq!(sub(&page.preview[4]), "A4");
    assert!(sub(&page.preview[5]).starts_with("Metric"));
    assert_eq!(sub(&page.preview[6]), "Montag");
    assert!(page.restart.is_visible());
    // The language: searched in itself.
    if let Some(c) = page.chooser.take() {
        c.dialog.close();
    }
    crate::time_page::show_locales(&page, false);
    let c = page.chooser.borrow().clone().unwrap();
    c.search.set_text("deutsch");
    settle("Deutsch", || c.shown() == vec!["de_DE"]);
    ui.apps.last_outcome.replace(None);
    crate::time_page::pick_language(&page, "en_GB");
    assert!(page.chooser.borrow().is_none());
    assert!(finish(&ui).ok);
    assert_eq!(tm_file(&dir).language.as_deref(), Some("en_GB.UTF-8"));
    assert_eq!(sub(&page.language_row), "British English (United Kingdom)");
    // Restart (after asking), Noctalia's clock settings.
    crate::time_page::restart(&page);
    assert!(dir.join("restarted").exists());
    page.noctalia_clock.emit_by_name::<()>("activated", &[]);
    assert_eq!(
        std::fs::read_to_string(dir.join("noctalia-opened")).unwrap(),
        "clock"
    );
    // A failure says so and changes nothing.
    std::fs::write(
        dir.join("computer-fails"),
        "Couldn't change these settings.",
    )
    .unwrap();
    ui.apps.last_outcome.replace(None);
    crate::time_page::pick_formats(&page, "fr_FR");
    assert!(!finish(&ui).ok);
    assert_eq!(page.status.label(), "Couldn't change these settings.");
    assert_eq!(tm_file(&dir).formats.as_deref(), Some("de_DE.UTF-8"));
}

#[gtk::test]
fn this_computers_name() {
    let (ui, dir) = tm_window("tm-name");
    let page = ui.time.clone();
    assert_eq!(page.name.text(), "kyle-framework");
    // Typed words become a name the system takes.
    crate::time_page::set_name(&page, "Den's Laptop");
    assert_eq!(page.name.text(), "dens-laptop");
    // A refresh while the change is on its way keeps the new name.
    crate::time_page::refresh(&page);
    assert_eq!(page.name.text(), "dens-laptop");
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "This computer's name: dens-laptop.");
    assert_eq!(tm_file(&dir).name.as_deref(), Some("dens-laptop"));
    assert_eq!(
        std::fs::read_to_string(dir.join("hostname")).unwrap(),
        "dens-laptop"
    );
    ui.apps.last_outcome.replace(None);
    crate::time_page::set_name(&page, "---");
    assert_eq!(page.status.label(), "The name can't be empty.");
    assert!(ui.apps.last_outcome.borrow().is_none(), "no job");
}

// M13: Settings → Printers.

fn pr_window(name: &str) -> (Rc<Ui>, PathBuf) {
    use gm_core::printers::{Job, Marker, Printer, PrintersState};
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    let canon = Printer {
        name: "Canon_G3070_series".into(),
        info: "Canon G3070 series".into(),
        make_model: "Canon G3070 series, driverless, cups-filters 2.0.1".into(),
        state: "idle".into(),
        device_uri: "implicitclass://Canon_G3070_series/".into(),
        markers: vec![
            Marker {
                name: "Black".into(),
                level: 80,
                color: "#000000".into(),
            },
            Marker {
                name: "Cyan".into(),
                level: -3,
                color: "#00FFFF".into(),
            },
        ],
        sides: vec!["one-sided".into()],
        media: vec!["na_letter_8.5x11in".into(), "iso_a4_210x297mm".into()],
        color_modes: vec!["color".into(), "monochrome".into()],
        qualities: vec!["draft".into(), "normal".into(), "high".into()],
        media_default: "na_letter_8.5x11in".into(),
        ..Printer::default()
    };
    let test = Printer {
        name: "Gimbal_Test".into(),
        info: "Gimbal Test Printer".into(),
        state: "idle".into(),
        reasons: vec!["media-empty-error".into()],
        device_uri: "ipp://localhost:8631/ipp/print".into(),
        sides: vec![
            "one-sided".into(),
            "two-sided-long-edge".into(),
            "two-sided-short-edge".into(),
        ],
        media: vec!["na_letter_8.5x11in".into(), "iso_a4_210x297mm".into()],
        media_default: "na_letter_8.5x11in".into(),
        ..Printer::default()
    };
    let state = PrintersState {
        printers: vec![canon, test],
        jobs: vec![Job {
            id: 7,
            name: String::new(),
            user: "bea".into(),
            state: "pending".into(),
            printer: "Gimbal_Test".into(),
            pages_done: 0,
        }],
        default: None,
    };
    std::fs::write(
        dir.join("printers-state.json"),
        serde_json::to_string(&state).unwrap(),
    )
    .unwrap();
    window::show_printers(&ui);
    spin();
    crate::printers_page::refresh(&ui.printers);
    (ui, dir)
}

fn pr_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("printers-calls")).unwrap_or_default()
}

fn pr_state(dir: &std::path::Path) -> gm_core::printers::PrintersState {
    serde_json::from_str(&std::fs::read_to_string(dir.join("printers-state.json")).unwrap())
        .unwrap()
}

#[gtk::test]
fn printers_listed_with_their_states_default_ink_and_jobs() {
    let (ui, dir) = pr_window("pr-list");
    let page = ui.printers.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.printers_row.clone()));
    let rows: Vec<(String, String)> = page
        .rows
        .borrow()
        .iter()
        .map(|(_, r)| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Canon G3070 series".to_string(), "Ready".to_string()),
            (
                "Gimbal Test Printer".to_string(),
                "Out of paper · 1 document waiting".to_string()
            ),
        ]
    );
    assert!(!page.empty.is_visible());
    // The Canon: ink, made the default.
    crate::printers_page::show_printer(&page, "Canon_G3070_series");
    let d = page.dialog.borrow().clone().unwrap();
    assert_eq!(d.ink_rows.borrow().len(), 2);
    assert_eq!(
        d.ink_rows.borrow()[1].subtitle().as_deref(),
        Some("Some left")
    );
    assert!(d.default_row.is_visible());
    assert!(!d.jobs.is_visible(), "no jobs");
    crate::printers_page::set_default(&page, &d);
    assert_eq!(
        pr_state(&dir).default.as_deref(),
        Some("Canon_G3070_series")
    );
    assert!(!d.default_row.is_visible());
    assert!(d.default_note.is_visible());
    assert!(
        page.rows.borrow()[0]
            .1
            .subtitle()
            .unwrap_or_default()
            .ends_with("· Default")
    );
    // A test page: your own job, cancelled without a password (PR4).
    crate::printers_page::test_page(&page, &d);
    assert_eq!(d.message.label(), "The test page is on its way.");
    assert_eq!(d.job_rows.borrow().len(), 1);
    let job = pr_state(&dir)
        .jobs
        .into_iter()
        .find(|j| j.user == "kyle")
        .unwrap();
    assert_eq!(job.name, "Test page");
    crate::printers_page::cancel(&page, &d, &job);
    assert!(d.job_rows.borrow().is_empty());
    assert!(pr_calls(&dir).contains(&format!("cancel {}", job.id)));
    d.dialog.close();
    // Someone else's job: through cups-pk-helper; refused without the
    // password.
    crate::printers_page::show_printer(&page, "Gimbal_Test");
    let d = page.dialog.borrow().clone().unwrap();
    let rows = d.job_rows.borrow().clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1.title(), "Someone else's document");
    assert_eq!(rows[0].1.subtitle().as_deref(), Some("Waiting · bea"));
    std::fs::write(
        dir.join("printers-fails"),
        "Nothing was changed: an administrator's password wasn't given.",
    )
    .unwrap();
    let theirs = pr_state(&dir).jobs[0].clone();
    crate::printers_page::cancel(&page, &d, &theirs);
    assert_eq!(
        d.message.label(),
        "Nothing was changed: an administrator's password wasn't given."
    );
    assert_eq!(pr_state(&dir).jobs.len(), 1);
    std::fs::remove_file(dir.join("printers-fails")).unwrap();
    crate::printers_page::cancel(&page, &d, &theirs);
    assert!(pr_state(&dir).jobs.is_empty());
    assert!(pr_calls(&dir).contains("cancel-any 7"));
}

#[gtk::test]
fn a_printers_choices_pause_and_remove() {
    let (ui, dir) = pr_window("pr-dialog");
    let page = ui.printers.clone();
    crate::printers_page::show_printer(&page, "Gimbal_Test");
    let d = page.dialog.borrow().clone().unwrap();
    // What the printer can do: two-sided yes; one color mode and no
    // qualities, so those lists are hidden.
    assert!(d.media.is_visible());
    assert!(d.sides.is_visible());
    assert!(!d.color.is_visible());
    assert!(!d.quality.is_visible());
    // Paper size and sides: this person's own (PR3).
    d.media.set_selected(1);
    d.sides.set_selected(1);
    let calls = pr_calls(&dir);
    assert!(
        calls.contains("options Gimbal_Test -o media=iso_a4_210x297mm"),
        "{calls}"
    );
    assert!(calls.contains("-o sides=two-sided-long-edge"), "{calls}");
    let saved: std::collections::HashMap<String, std::collections::HashMap<String, String>> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("lpoptions.json")).unwrap())
            .unwrap();
    assert_eq!(saved["Gimbal_Test"]["media"], "iso_a4_210x297mm");
    // Read back when the dialog opens again.
    d.dialog.close();
    crate::printers_page::show_printer(&page, "Gimbal_Test");
    let d = page.dialog.borrow().clone().unwrap();
    assert_eq!(d.media.selected(), 1);
    assert_eq!(d.sides.selected(), 1);
    // Pause and resume.
    assert_eq!(d.pause.title(), "Pause");
    crate::printers_page::toggle_pause(&page, &d);
    assert_eq!(d.pause.title(), "Resume");
    assert!(
        page.rows.borrow()[1]
            .1
            .subtitle()
            .unwrap_or_default()
            .starts_with("Out of paper"),
        "a reason still says more than Paused"
    );
    crate::printers_page::toggle_pause(&page, &d);
    assert!(pr_calls(&dir).contains("pause Gimbal_Test\nresume Gimbal_Test"));
    // Remove: the dialog closes and the row goes.
    crate::printers_page::remove(&page, &d);
    assert!(page.dialog.borrow().is_none());
    assert_eq!(page.rows.borrow().len(), 1);
    assert!(pr_calls(&dir).contains("remove Gimbal_Test"));
}

#[gtk::test]
fn adding_printers_found_and_by_address() {
    let (ui, dir) = pr_window("pr-add");
    let page = ui.printers.clone();
    std::fs::write(
        dir.join("found.json"),
        serde_json::to_string(&vec![
            ("Canon G3070 series", "ipps://canon.local:443/ipp/print"),
            ("Office Laser", "ipp://office.local:631/ipp/print"),
        ])
        .unwrap(),
    )
    .unwrap();
    let mut probes = std::collections::HashMap::new();
    probes.insert("ipp://192.168.1.50/ipp/print", ("Old Printer 2000", false));
    probes.insert("ipp://192.168.1.60/ipp/print", ("Brother HL-L2350DW", true));
    std::fs::write(
        dir.join("probe.json"),
        serde_json::to_string(&probes).unwrap(),
    )
    .unwrap();
    page.add.emit_by_name::<()>("activated", &[]);
    let ad = page.add_dialog.borrow().clone().unwrap();
    // The Canon is added already: only the other one.
    let found: Vec<String> = ad
        .found_rows
        .borrow()
        .iter()
        .map(|(n, ..)| n.clone())
        .collect();
    assert_eq!(found, vec!["Office Laser"]);
    // By address: words for each kind of failure.
    ad.address.set_text("not an address!");
    crate::printers_page::add_by_address(&page, &ad);
    assert_eq!(ad.message.label(), "That address doesn't look right.");
    ad.address.set_text("192.168.1.99");
    crate::printers_page::add_by_address(&page, &ad);
    assert_eq!(ad.message.label(), "Nothing answered at that address.");
    ad.address.set_text("192.168.1.50");
    crate::printers_page::add_by_address(&page, &ad);
    assert_eq!(
        ad.message.label(),
        "This printer needs a driver that Gimbal doesn't include."
    );
    // Refused without the password, then added.
    std::fs::write(
        dir.join("printers-fails"),
        "Nothing was changed: an administrator's password wasn't given.",
    )
    .unwrap();
    ad.address.set_text("192.168.1.60");
    crate::printers_page::add_by_address(&page, &ad);
    assert_eq!(
        ad.message.label(),
        "Nothing was changed: an administrator's password wasn't given."
    );
    std::fs::remove_file(dir.join("printers-fails")).unwrap();
    crate::printers_page::add_by_address(&page, &ad);
    assert!(page.add_dialog.borrow().is_none(), "the dialog closes");
    assert!(
        pr_calls(&dir).contains("add Brother_Hl_L2350dw ipp://192.168.1.60/ipp/print"),
        "{}",
        pr_calls(&dir)
    );
    assert_eq!(page.rows.borrow().len(), 3);
    // From the found list.
    page.add.emit_by_name::<()>("activated", &[]);
    let ad = page.add_dialog.borrow().clone().unwrap();
    let row = ad.found_rows.borrow()[0].2.clone();
    row.emit_by_name::<()>("activated", &[]);
    assert!(pr_calls(&dir).contains("add Office_Laser ipp://office.local:631/ipp/print"));
    assert_eq!(page.rows.borrow().len(), 4);
}

// M14: Settings → Default apps.

fn da_app(id: &str, name: &str, types: &[&str]) -> gm_core::defaults::App {
    gm_core::defaults::App {
        id: id.into(),
        name: name.into(),
        shown: true,
        types: types.iter().map(|t| t.to_string()).collect(),
    }
}

fn da_apps() -> Vec<gm_core::defaults::App> {
    vec![
        da_app(
            "zen.desktop",
            "Zen Browser",
            &[
                "x-scheme-handler/http",
                "x-scheme-handler/https",
                "x-scheme-handler/mailto",
                "text/html",
                "application/xhtml+xml",
                "application/pdf",
                "image/png",
                "image/jpeg",
            ],
        ),
        da_app(
            "io.github.kcanady21.Gimage.desktop",
            "Gimage",
            &["image/png", "image/jpeg", "image/heic"],
        ),
        da_app(
            "io.github.kcanady21.GimbalText.desktop",
            "Gimbal Text",
            &["text/plain", "text/x-nix", "application/json"],
        ),
        da_app("vim.desktop", "Vim", &["text/plain", "text/x-nix"]),
        da_app(
            "io.github.kcanady21.GimbalFiles.desktop",
            "Gimbal Files",
            &["inode/directory"],
        ),
        da_app("half.desktop", "Half Browser", &["x-scheme-handler/https"]),
        gm_core::defaults::App {
            shown: false,
            ..da_app("hidden.desktop", "Hidden Viewer", &["image/png"])
        },
    ]
}

const DA_SYSTEM: &str = "[Default Applications]
x-scheme-handler/http=zen.desktop
x-scheme-handler/https=zen.desktop
text/html=zen.desktop
application/xhtml+xml=zen.desktop
application/pdf=zen.desktop
image/png=io.github.kcanady21.Gimage.desktop
image/jpeg=io.github.kcanady21.Gimage.desktop
image/heic=io.github.kcanady21.Gimage.desktop
text/plain=io.github.kcanady21.GimbalText.desktop
text/x-nix=io.github.kcanady21.GimbalText.desktop
application/json=io.github.kcanady21.GimbalText.desktop
inode/directory=io.github.kcanady21.GimbalFiles.desktop
";

fn da_write_apps(dir: &std::path::Path, apps: &[gm_core::defaults::App]) {
    std::fs::write(
        dir.join("defaults-apps.json"),
        serde_json::to_string(apps).unwrap(),
    )
    .unwrap();
}

fn da_window(name: &str, setup: impl FnOnce(&std::path::Path)) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    da_write_apps(&dir, &da_apps());
    std::fs::write(dir.join("defaults-system.list"), DA_SYSTEM).unwrap();
    std::fs::write(
        dir.join("defaults-descriptions.json"),
        r#"{"image/png":"PNG image","text/x-nix":"Nix source code","text/plain":"plain text document"}"#,
    )
    .unwrap();
    setup(&dir);
    window::show_defaults(&ui);
    spin();
    crate::defaults_page::refresh(&ui.defaults);
    (ui, dir)
}

fn da_row(ui: &Ui, id: &str) -> Rc<crate::defaults_page::KindRow> {
    ui.defaults
        .kinds
        .iter()
        .find(|k| k.kind.id == id)
        .cloned()
        .unwrap()
}

fn combo_shows(c: &adw::ComboRow) -> String {
    c.selected_item()
        .and_downcast::<gtk::StringObject>()
        .map(|s| s.string().to_string())
        .unwrap_or_default()
}

fn combo_pick(c: &adw::ComboRow, words: &str) {
    let i = combo_words(c)
        .iter()
        .position(|w| w == words)
        .unwrap_or_else(|| panic!("no {words} in {:?}", combo_words(c)));
    c.set_selected(i as u32);
    spin();
}

fn da_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("defaults-calls")).unwrap_or_default()
}

fn da_person(dir: &std::path::Path) -> gm_core::defaults::MimeApps {
    gm_core::defaults::MimeApps::parse(
        &std::fs::read_to_string(dir.join("mimeapps.list")).unwrap_or_default(),
    )
}

#[gtk::test]
fn default_apps_show_gimbals_choices_and_a_kind_with_no_app() {
    let (ui, _) = da_window("da-list", |_| {});
    assert_eq!(ui.pages.selected_row(), Some(ui.defaults_row.clone()));
    let web = da_row(&ui, "web");
    assert!(web.combo.is_visible());
    // Half Browser opens https only: not offered.
    assert_eq!(
        combo_words(&web.combo),
        vec!["Zen Browser (Gimbal's choice)"]
    );
    assert_eq!(combo_shows(&web.combo), "Zen Browser (Gimbal's choice)");
    let images = da_row(&ui, "images");
    // The hidden viewer isn't offered.
    assert_eq!(
        combo_words(&images.combo),
        vec!["Gimage (Gimbal's choice)", "Zen Browser"]
    );
    assert_eq!(combo_shows(&images.combo), "Gimage (Gimbal's choice)");
    assert_eq!(images.combo.subtitle().unwrap_or_default(), "");
    // Nobody chose for email: Zen opens it, with no "Gimbal's choice".
    assert_eq!(combo_shows(&da_row(&ui, "email").combo), "Zen Browser");
    // No app for music or video.
    for k in ["music", "video"] {
        let r = da_row(&ui, k);
        assert!(!r.combo.is_visible(), "{k}");
        assert!(r.none.is_visible(), "{k}");
        assert_eq!(
            r.none.subtitle().unwrap_or_default(),
            "No app installed can open these"
        );
    }
    assert!(!ui.defaults.reset.is_visible(), "nothing to go back from");
    assert_vanilla(&ui, "default apps");
}

#[gtk::test]
fn picking_an_app_for_images_moves_the_types_it_opens_and_going_back() {
    let (ui, dir) = da_window("da-pick", |dir| {
        // The desktop's own list names the hidden viewer: it wins.
        std::fs::write(
            dir.join("mango-mimeapps.list"),
            "[Default Applications]\nimage/png=hidden.desktop\n",
        )
        .unwrap();
    });
    let page = ui.defaults.clone();
    let images = da_row(&ui, "images");
    assert_eq!(combo_shows(&images.combo), "Hidden Viewer");
    assert!(page.reset.is_visible());
    combo_pick(&images.combo, "Zen Browser");
    assert!(
        da_calls(&dir).contains("set zen.desktop image/jpeg image/png"),
        "{}",
        da_calls(&dir)
    );
    let p = da_person(&dir);
    assert_eq!(p.first("image/png"), Some("zen.desktop"));
    assert_eq!(p.first("image/jpeg"), Some("zen.desktop"));
    assert_eq!(p.first("image/heic"), None, "Zen doesn't open HEIC");
    // The desktop's line is gone, so it can't win.
    assert!(
        !std::fs::read_to_string(dir.join("mango-mimeapps.list"))
            .unwrap()
            .contains("image/png")
    );
    assert_eq!(combo_shows(&images.combo), "Zen Browser");
    assert_eq!(
        images.combo.subtitle().unwrap_or_default(),
        "Some types still open in Gimage"
    );
    // Gimbal's own app again: the person's lines go, so they follow
    // Gimbal's choice.
    combo_pick(&images.combo, "Gimage (Gimbal's choice)");
    assert!(
        da_calls(&dir).contains("reset image/jpeg image/png"),
        "{}",
        da_calls(&dir)
    );
    assert_eq!(da_person(&dir).first("image/png"), None);
    assert_eq!(combo_shows(&images.combo), "Gimage (Gimbal's choice)");
    assert_eq!(images.combo.subtitle().unwrap_or_default(), "");
    // Text files: Vim takes the types it opens.
    let text = da_row(&ui, "text");
    combo_pick(&text.combo, "Vim");
    assert_eq!(da_person(&dir).first("text/x-nix"), Some("vim.desktop"));
    assert_eq!(da_person(&dir).first("application/json"), None);
    assert_eq!(
        text.combo.subtitle().unwrap_or_default(),
        "Some types still open in Gimbal Text"
    );
    // Back to Gimbal's choices.
    assert!(page.reset.is_visible());
    crate::defaults_page::reset_all(&page);
    assert!(da_calls(&dir).contains("reset "), "{}", da_calls(&dir));
    assert!(da_person(&dir).defaults.is_empty());
    assert_eq!(combo_shows(&images.combo), "Gimage (Gimbal's choice)");
    assert_eq!(images.combo.subtitle().unwrap_or_default(), "");
    assert_eq!(combo_shows(&text.combo), "Gimbal Text (Gimbal's choice)");
    assert!(!page.reset.is_visible());
}

#[gtk::test]
fn a_failed_save_says_so() {
    let (ui, dir) = da_window("da-fail", |_| {});
    std::fs::write(
        dir.join("defaults-fails"),
        "Couldn't save the choice: no room",
    )
    .unwrap();
    let images = da_row(&ui, "images");
    combo_pick(&images.combo, "Zen Browser");
    // The save runs off the main thread: wait for its answer (one spin
    // wasn't always enough on a busy machine; 0.39.1 and AI6 + AI7 saw it).
    settle("the failure", || ui.defaults.status.is_visible());
    assert_eq!(
        ui.defaults.status.label(),
        "Couldn't save the choice: no room"
    );
    assert_eq!(combo_shows(&images.combo), "Gimage (Gimbal's choice)");
    assert!(da_calls(&dir).is_empty());
}

#[gtk::test]
fn other_file_types_are_searched_changed_and_reset() {
    let (ui, dir) = da_window("da-types", |_| {});
    let page = ui.defaults.clone();
    page.other.emit_by_name::<()>("activated", &[]);
    let d = page.types.borrow().clone().unwrap();
    let titles: Vec<String> = d
        .rows
        .borrow()
        .iter()
        .map(|r| r.combo.title().to_string())
        .collect();
    assert!(
        titles.contains(&"Nix source code".to_string()),
        "{titles:?}"
    );
    assert!(titles.contains(&"PNG image".to_string()));
    d.search.set_text("nix");
    settle("the search", || {
        d.rows
            .borrow()
            .iter()
            .filter(|r| r.combo.is_visible())
            .map(|r| r.t.clone())
            .collect::<Vec<_>>()
            == vec!["text/x-nix".to_string()]
    });
    let nix = d
        .rows
        .borrow()
        .iter()
        .find(|r| r.t == "text/x-nix")
        .cloned()
        .unwrap();
    assert_eq!(nix.combo.subtitle().unwrap_or_default(), "text/x-nix");
    assert!(!nix.reset.is_visible());
    combo_pick(&nix.combo, "Vim");
    assert!(da_calls(&dir).contains("set vim.desktop text/x-nix"));
    assert_eq!(da_person(&dir).first("text/x-nix"), Some("vim.desktop"));
    assert_eq!(da_person(&dir).first("text/plain"), None, "only that type");
    let nix = d
        .rows
        .borrow()
        .iter()
        .find(|r| r.t == "text/x-nix")
        .cloned()
        .unwrap();
    assert!(nix.reset.is_visible());
    assert!(page.reset.is_visible());
    nix.reset.emit_clicked();
    assert!(da_calls(&dir).contains("reset text/x-nix"));
    assert!(da_person(&dir).defaults.is_empty());
    d.search.set_text("nothing like this");
    settle("no match", || d.empty.is_visible());
    d.dialog.force_close();
    assert!(page.types.borrow().is_none());
}

#[gtk::test]
fn changes_made_elsewhere_and_apps_installed_show_up_while_shown() {
    let (ui, dir) = da_window("da-live", |_| {});
    // Gimbal Files' "Always use" or a browser's own button.
    std::fs::write(
        dir.join("mimeapps.list"),
        "[Default Applications]\nimage/png=zen.desktop\n",
    )
    .unwrap();
    let images = da_row(&ui, "images");
    settle("the change made elsewhere", || {
        combo_shows(&images.combo) == "Zen Browser"
    });
    assert!(ui.defaults.reset.is_visible());
    // A music player installed from the Store.
    let mut apps = da_apps();
    apps.push(da_app(
        "player.desktop",
        "Music Player",
        &["audio/mpeg", "audio/flac"],
    ));
    da_write_apps(&dir, &apps);
    let music = da_row(&ui, "music");
    settle("the new app", || music.combo.is_visible());
    assert_eq!(combo_shows(&music.combo), "Music Player");
    // Zen removed: images go back to Gimbal's choice by themselves.
    apps.retain(|a| a.id != "zen.desktop");
    da_write_apps(&dir, &apps);
    settle("the removed app", || {
        combo_shows(&images.combo) == "Gimage (Gimbal's choice)"
    });
    // Only Half Browser is left for links: it opens them now, though
    // it isn't offered for the web (it doesn't open http).
    assert_eq!(combo_shows(&da_row(&ui, "web").combo), "Half Browser");
}

// M15: Settings → About & firmware.

fn ab_details() -> gm_core::about::Details {
    use gm_core::about::{Details, Disk};
    Details {
        name: "kyle-framework".into(),
        model: "Framework Laptop 13 (AMD Ryzen 7040Series)".into(),
        bios: Some("03.20 (June 23, 2026)".into()),
        cpu: "AMD Ryzen 5 7640U, 6 cores (12 threads)".into(),
        memory: "64 GB".into(),
        graphics: vec![
            "AMD Radeon 740M / 760M / 780M Graphics".into(),
            "AMD Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M".into(),
        ],
        disks: vec![
            Disk {
                device: "nvme0n1".into(),
                model: "CT1000P310SSD8".into(),
                bytes: 1_000_204_886_016,
                system: true,
                free: Some(412_000_000_000),
                ..Disk::default()
            },
            Disk {
                device: "sda".into(),
                model: "USB stick".into(),
                bytes: 64_000_000_000,
                usb: true,
                ..Disk::default()
            },
        ],
        gimbal: ("Gimbal OS, Dec 6, 2026".into(), "Version df196ac".into()),
        nixos: Some("NixOS 26.11 (Zokor)".into()),
        kernel: "7.3.6".into(),
        mango: Some("0.19.3".into()),
        noctalia: Some("5.6.0".into()),
        manager: "0.24.0".into(),
    }
}

/// A webcam with an update (fwupd's test device), the BIOS up to date and
/// a processor fwupd can't update.
fn ab_devices() -> Vec<gm_core::firmware::Device> {
    use gm_core::firmware::{Device, Release, device_flag as f, release_flag as r};
    vec![
        Device {
            id: "webcam".into(),
            name: "Integrated Webcam™".into(),
            vendor: "ACME Corp.".into(),
            version: "1.2.2".into(),
            icon: "camera-web".into(),
            flags: f::UPDATABLE | f::SUPPORTED,
            releases: vec![Release {
                remote: "lvfs".into(),
                version: "1.2.4".into(),
                description: "<p>Fixes another bug with the flux capacitor.</p>".into(),
                checksums: vec!["a".repeat(64)],
                locations: vec!["https://fwupd.org/downloads/x-fakedevice124.cab".into()],
                size: 10,
                flags: r::IS_UPGRADE | r::TRUSTED_METADATA | r::TRUSTED_PAYLOAD,
                ..Release::default()
            }],
            ..Device::default()
        },
        Device {
            id: "bios".into(),
            name: "System Firmware".into(),
            vendor: "Framework".into(),
            version: "0.0.3.20".into(),
            flags: f::INTERNAL | f::UPDATABLE | f::REQUIRE_AC | f::NEEDS_REBOOT,
            ..Device::default()
        },
        Device {
            id: "cpu".into(),
            name: "Ryzen 5 7640U".into(),
            vendor: "AMD".into(),
            flags: f::INTERNAL,
            ..Device::default()
        },
    ]
}

fn ab_write_devices(dir: &std::path::Path, d: &[gm_core::firmware::Device]) {
    std::fs::write(
        dir.join("firmware-devices.json"),
        serde_json::to_string(d).unwrap(),
    )
    .unwrap();
}

fn ab_window(name: &str, setup: impl FnOnce(&std::path::Path)) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    std::fs::write(
        dir.join("about.json"),
        serde_json::to_string(&ab_details()).unwrap(),
    )
    .unwrap();
    ab_write_devices(&dir, &ab_devices());
    let checked = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 20 * 60;
    std::fs::write(
        dir.join("firmware-remotes.json"),
        format!(r#"[{{"id":"lvfs","kind":1,"enabled":true,"mtime":{checked},"uri":"https://cdn.fwupd.org/downloads/firmware.xml.zst","base":"https://fwupd.org/downloads"}}]"#),
    )
    .unwrap();
    setup(&dir);
    window::show_about(&ui);
    let page = ui.about.clone();
    settle("the details", || page.details.borrow().is_some());
    settle("fwupd's answer", || {
        page.fw_status.label() != "Reading…" && page.busy.borrow().is_none()
    });
    spin();
    (ui, dir)
}

fn ab_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("firmware-calls")).unwrap_or_default()
}

fn ab_row(ui: &Ui, id: &str) -> Rc<crate::about_page::FwRow> {
    ui.about
        .rows
        .borrow()
        .iter()
        .find(|r| r.id == id)
        .cloned()
        .unwrap_or_else(|| panic!("no firmware row {id}"))
}

fn ab_titles(ui: &Ui) -> Vec<String> {
    ui.about
        .rows
        .borrow()
        .iter()
        .map(|r| r.row.title().to_string())
        .collect()
}

#[gtk::test]
fn about_shows_this_computer_and_its_software_and_copies_them() {
    let (ui, _) = ab_window("ab-about", |_| {});
    assert_eq!(ui.pages.selected_row(), Some(ui.about_row.clone()));
    let a = ui.about.clone();
    let sub = |r: &adw::ActionRow| r.subtitle().unwrap_or_default().to_string();
    assert_eq!(sub(&a.name), "kyle-framework");
    assert_eq!(sub(&a.model), "Framework Laptop 13 (AMD Ryzen 7040Series)");
    assert_eq!(sub(&a.bios), "03.20 (June 23, 2026)");
    assert_eq!(sub(&a.cpu), "AMD Ryzen 5 7640U, 6 cores (12 threads)");
    assert_eq!(sub(&a.memory), "64 GB");
    assert_eq!(a.graphics.title(), "Graphics cards");
    assert_eq!(
        sub(&a.graphics),
        "AMD Radeon 740M / 760M / 780M Graphics\nAMD Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M"
    );
    // The USB stick isn't this computer's storage.
    assert_eq!(sub(&a.storage), "CT1000P310SSD8, 1.0 TB (412 GB free)");
    assert_eq!(a.gimbal.title(), "Gimbal OS, Dec 6, 2026");
    assert_eq!(sub(&a.gimbal), "Version df196ac");
    assert_eq!(sub(&a.nixos), "NixOS 26.11 (Zokor)");
    assert_eq!(sub(&a.kernel), "Linux 7.3.6");
    assert_eq!(sub(&a.desktop), "Mango 0.19.3, Noctalia 5.6.0");
    assert_eq!(sub(&a.manager), "0.24.0");

    // Copy details puts the text on the clipboard.
    a.copy.emit_activate();
    assert!(a.copied.is_visible());
    let clip = a.root.clipboard();
    let got: Rc<std::cell::RefCell<Option<String>>> = Rc::default();
    let g = got.clone();
    glib::spawn_future_local(async move {
        let t = clip.read_text_future().await.ok().flatten();
        g.replace(Some(t.map(|t| t.to_string()).unwrap_or_default()));
    });
    settle("the clipboard", || got.borrow().is_some());
    let text = got.borrow().clone().unwrap();
    assert_eq!(text, gm_core::about::copy_text(&ab_details()));
    assert!(text.contains("Storage: CT1000P310SSD8") && !text.contains("USB stick"));
    assert!(!text.to_lowercase().contains("serial"));

    // "Change…" by the name goes to Time & language.
    a.change_name.emit_clicked();
    spin();
    assert_eq!(ui.pages.selected_row(), Some(ui.time_row.clone()));
    window::show_about(&ui);
    spin();
    assert_vanilla(&ui, "about");
}

#[gtk::test]
fn firmware_up_to_date_an_update_with_progress_and_check_now() {
    let (ui, dir) = ab_window("ab-fw", |_| {});
    let a = ui.about.clone();
    assert_eq!(
        a.fw_status.label(),
        "1 update is available. Checked 20 minutes ago."
    );
    // The update first, then the BIOS; the processor only with Show all.
    assert_eq!(
        ab_titles(&ui),
        vec!["Integrated Webcam™", "System firmware (BIOS)"]
    );
    let bios = ab_row(&ui, "bios");
    assert_eq!(
        bios.row.subtitle().to_string(),
        "Version 0.0.3.20 · Up to date"
    );
    assert!(!bios.update.is_visible() || bios.update.parent().is_none());
    a.show_all.set_active(true);
    spin();
    assert_eq!(
        ab_titles(&ui),
        vec![
            "Integrated Webcam™",
            "System firmware (BIOS)",
            "Ryzen 5 7640U"
        ]
    );
    a.show_all.set_active(false);
    spin();

    let cam = ab_row(&ui, "webcam");
    assert_eq!(
        cam.row.subtitle().to_string(),
        "Version 1.2.2 · 1.2.4 is available"
    );
    assert!(
        cam.notes
            .label()
            .contains("Fixes another bug with the flux capacitor.")
    );
    assert!(
        cam.notes
            .label()
            .contains("The device can't be used while it updates.")
    );
    assert!(cam.update.is_sensitive());
    cam.update.emit_clicked();
    // Progress shows while it runs, and nothing else can start.
    let seen: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    settle("the install", || {
        if let Some(r) = ui.about.rows.borrow().iter().find(|r| r.id == "webcam")
            && r.progress_row.is_visible()
        {
            let t = r.progress_row.title().to_string();
            if !seen.borrow().contains(&t) {
                seen.borrow_mut().push(t);
            }
        }
        ui.about.busy.borrow().is_none()
    });
    assert!(
        seen.borrow().iter().any(|t| t == "Writing…"),
        "{:?}",
        seen.borrow()
    );
    assert!(ab_calls(&dir).contains("install webcam 1.2.4"));
    settle("the new state", || {
        a.fw_status.label().starts_with("Everything is up to date.")
    });
    assert_eq!(
        ab_row(&ui, "webcam").row.subtitle().to_string(),
        "Version 1.2.4 · Up to date"
    );
    assert!(!a.restart.is_visible(), "the webcam needs no restart");

    // Check now.
    a.check.emit_clicked();
    settle("the check", || ab_calls(&dir).contains("refresh"));
    settle("the check's end", || {
        a.busy.borrow().is_none() && a.fw_status.label().contains("Checked just now.")
    });
}

#[gtk::test]
fn an_update_that_needs_a_restart_and_one_refused_on_battery() {
    use gm_core::firmware::{Release, problem, release_flag as r};
    let (ui, dir) = ab_window("ab-restart", |dir| {
        let mut d = ab_devices();
        d[1].releases = vec![Release {
            remote: "lvfs".into(),
            version: "0.0.3.21".into(),
            description: "<p>Fixes sleep.</p><ul><li>Better fans</li></ul>".into(),
            checksums: vec!["b".repeat(64)],
            locations: vec!["https://fwupd.org/downloads/bios.cab".into()],
            flags: r::IS_UPGRADE,
            ..Release::default()
        }];
        // A dock that can't update while it's in use.
        d.push(gm_core::firmware::Device {
            id: "dock".into(),
            name: "USB-C Dock".into(),
            version: "1.0".into(),
            flags: gm_core::firmware::device_flag::UPDATABLE,
            problems: problem::IN_USE,
            releases: vec![Release {
                version: "1.1".into(),
                flags: r::IS_UPGRADE,
                ..Release::default()
            }],
            ..gm_core::firmware::Device::default()
        });
        ab_write_devices(dir, &d);
    });
    let a = ui.about.clone();
    assert_eq!(
        a.fw_status.label(),
        "3 updates are available. Checked 20 minutes ago."
    );
    let dock = ab_row(&ui, "dock");
    assert!(!dock.update.is_sensitive(), "the dock is in use");
    assert!(
        dock.row
            .subtitle()
            .to_string()
            .contains("The device is in use.")
    );
    let bios = ab_row(&ui, "bios");
    assert!(bios.notes.label().contains("Fixes sleep.\n\n• Better fans"));
    assert!(
        bios.notes
            .label()
            .contains("Finishes when the computer restarts.")
    );
    assert!(bios.notes.label().contains("Keep the charger plugged in."));

    // On battery, fwupd refuses: its reason in words, nothing changed.
    std::fs::write(
        dir.join("firmware-fails"),
        "org.freedesktop.fwupd.AcPowerRequired: Cannot install update when not on AC power unless forced",
    )
    .unwrap();
    bios.update.emit_clicked();
    settle("the refusal", || {
        a.busy.borrow().is_none()
            && a.fw_status.label() == "Plug in the charger first, then try again."
    });
    assert!(!a.restart.is_visible());
    assert!(
        ab_row(&ui, "bios")
            .row
            .subtitle()
            .to_string()
            .contains("0.0.3.21 is available")
    );

    // Plugged in: it installs and waits for a restart.
    ab_row(&ui, "bios").update.emit_clicked();
    settle("the restart line", || a.restart.is_visible());
    assert_eq!(
        a.restart.title(),
        "Restart to finish updating System firmware (BIOS)."
    );
    assert_eq!(
        ab_row(&ui, "bios").row.subtitle().to_string(),
        "Version 0.0.3.20 · An update is waiting for a restart."
    );
    assert!(a.fw_status.label().starts_with("2 updates are available."));
    a.restart_now.emit_clicked();
    spin();
    assert!(ab_calls(&dir).contains("restart"), "{}", ab_calls(&dir));
}

#[gtk::test]
fn without_fwupd_the_page_says_so_and_the_library_lists_firmware() {
    let (ui, dir) = ab_window("ab-none", |dir| {
        std::fs::write(dir.join("firmware-none"), "").unwrap();
    });
    let a = ui.about.clone();
    assert_eq!(a.fw_status.label(), "fwupd isn't running on this computer.");
    assert!(!a.check.is_visible());
    assert!(a.rows.borrow().is_empty());
    // The Library says nothing about firmware either.
    crate::library_page::refresh(&ui.apps);
    spin();
    assert!(!ui.apps.system.firmware.is_visible());

    // With fwupd and an update waiting: the Library's line, and Show.
    std::fs::remove_file(dir.join("firmware-none")).unwrap();
    crate::library_page::refresh(&ui.apps);
    settle("the firmware line", || ui.apps.system.firmware.is_visible());
    assert_eq!(
        ui.apps.system.firmware.title(),
        "A firmware update is ready for Integrated Webcam™."
    );
    ui.tabs.set_visible_child_name("library");
    ui.apps.system.show_firmware.emit_clicked();
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("settings"));
    assert_eq!(ui.pages.selected_row(), Some(ui.about_row.clone()));
}

// M16: Settings → Storage.

/// A stand-in system drive: 20 systems (the one in use is 20), 3.4 GB of
/// unused store paths, a Zen cache and a Rust build folder made for real
/// under the stand-in's home, a big download, two unused Flatpak runtimes,
/// snapshots with a finding, and another drive.
fn st_window(name: &str, setup: impl FnOnce(&std::path::Path)) -> (Rc<Ui>, PathBuf) {
    use gm_core::storage::*;
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    let home = dir.join("home");
    let zen = home.join(".cache/zen");
    std::fs::create_dir_all(zen.join("cache2")).unwrap();
    std::fs::write(zen.join("cache2/entry"), "x").unwrap();
    let proj = home.join("Code/gimbal-manager");
    std::fs::create_dir_all(proj.join("target/debug")).unwrap();
    std::fs::write(proj.join("Cargo.toml"), "").unwrap();
    std::fs::write(
        proj.join("target/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55",
    )
    .unwrap();
    std::fs::write(proj.join("target/debug/gimbal-manager"), "binary").unwrap();
    let systems: Vec<gm_core::generations::Generation> = (1..=20)
        .map(|n| gm_core::generations::Generation {
            number: n,
            system: PathBuf::from(format!("/nix/store/s{n}")),
            time: 1_795_900_000 + i64::from(n) * 3600,
        })
        .collect();
    let mut parts = std::collections::BTreeMap::new();
    for (id, b) in [
        ("system", 48_000_000_000u64),
        ("snapshots", 550_000_000),
        ("flatpak", 2_000_000_000),
        ("caches", 109_818_000_000),
        ("trash", 300_000_000),
        ("files", 4_800_000_000),
        ("logs", 505_000_000),
    ] {
        parts.insert(id.to_string(), b);
    }
    let state = StorageState {
        size: 1_000_000_000_000,
        free: 14_000_000_000,
        parts,
        unused: Some(3_400_000_000),
        systems,
        marks: Vec::new(),
        mark_dates: Vec::new(),
        marked_bytes: None,
        current: 20,
        booted: None,
        caches: vec![
            Cache {
                path: proj.join("target"),
                bytes: 109_000_000_000,
            },
            Cache {
                path: zen.clone(),
                bytes: 818_000_000,
            },
            Cache {
                path: home.join(".cache/fontconfig"),
                bytes: 2_000_000,
            },
        ],
        downloads: vec![(home.join("Downloads/ubuntu.iso"), 6_000_000_000)],
        flatpak: vec![
            UnusedRuntime {
                id: "org.freedesktop.Platform.GL.default".into(),
                branch: "25.08".into(),
                size: Some(462_000_000),
                user: false,
            },
            UnusedRuntime {
                id: "org.gnome.Platform".into(),
                branch: "50".into(),
                size: Some(1_100_000_000),
                user: false,
            },
        ],
        snapshots: Some(SnapshotSpace {
            bytes: 12_000_000_000,
            snapshots: 27,
            measured: true,
            time: 1,
        }),
        findings: vec![Finding {
            id: "growth-1".into(),
            kind: "growth".into(),
            bytes: 12_000_000_000,
            folder: "models".into(),
            kept_bytes: 11_000_000_000,
            time: 1,
            ..Finding::default()
        }],
        other_drives: vec![OtherDrive {
            mount: "/home/kyle/Games".into(),
            size: 2_000_000_000_000,
            free: 1_500_000_000_000,
        }],
    };
    std::fs::write(
        dir.join("storage-state.json"),
        serde_json::to_string(&state).unwrap(),
    )
    .unwrap();
    setup(&dir);
    window::show_storage(&ui);
    spin();
    crate::storage_page::refresh(&ui.storage);
    spin();
    (ui, dir)
}

fn st_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("storage-calls")).unwrap_or_default()
}

fn st_part(ui: &Ui, id: &str) -> String {
    ui.storage
        .parts
        .iter()
        .find(|(i, _)| i == id)
        .map(|(_, r)| r.subtitle().unwrap_or_default().to_string())
        .unwrap()
}

fn sub(r: &adw::ActionRow) -> String {
    r.subtitle().unwrap_or_default().to_string()
}

#[gtk::test]
fn storage_shows_the_drives_parts_and_what_can_be_freed() {
    let (ui, _) = st_window("st-show", |_| {});
    assert_eq!(ui.pages.selected_row(), Some(ui.storage_row.clone()));
    let p = ui.storage.clone();
    assert_eq!(
        p.drive.description().unwrap_or_default(),
        "14 GB free of 1.0 TB"
    );
    assert_eq!(st_part(&ui, "system"), "48 GB");
    assert_eq!(st_part(&ui, "caches"), "110 GB");
    assert_eq!(st_part(&ui, "logs"), "505 MB");
    assert_eq!(
        sub(&p.systems),
        "19 earlier systems, the oldest from Nov 28"
    );
    assert!(p.remove.is_sensitive());
    assert_eq!(sub(&p.unused), "Up to 3.4 GB can be freed");
    assert!(p.clean.is_sensitive());
    assert_eq!(sub(&p.trash), "300 MB");
    assert!(
        sub(&p.flatpak)
            .starts_with("2 unused runtimes, 1.6 GB: org.freedesktop.Platform.GL.default 25.08"),
        "{}",
        sub(&p.flatpak)
    );
    // Caches: the build folder first, then Zen; fontconfig is small.
    let caches: Vec<(String, String)> = p
        .cache_rows
        .borrow()
        .iter()
        .map(|(_, r, _)| (r.title().to_string(), sub(r)))
        .collect();
    assert_eq!(caches[0].0, "Rust build folder: gimbal-manager");
    assert_eq!(caches[0].1, "~/Code/gimbal-manager/target · 109 GB");
    assert_eq!(caches[1].0, "Zen Browser");
    assert_eq!(
        caches[2],
        (
            "Other caches".to_string(),
            "1 smaller folder · 2.0 MB".to_string()
        )
    );
    assert!(p.downloads.is_visible());
    assert_eq!(p.download_rows.borrow()[0].1.title(), "ubuntu.iso");
    assert!(p.snapshots.is_visible());
    assert!(
        p.snapshots
            .description()
            .unwrap_or_default()
            .starts_with("27 snapshots keep 12 GB")
    );
    let finding = &p.snapshot_rows.borrow()[0];
    assert_eq!(finding.1.title(), "Snapshots grew by 12 GB");
    assert!(finding.2.is_some(), "Free… is offered");
    assert!(p.others.is_visible());
    assert_vanilla(&ui, "storage");
}

#[gtk::test]
fn storage_says_what_the_known_good_systems_take() {
    let (ui, dir) = st_window("st-marked", |_| {});
    let p = ui.storage.clone();
    assert!(!p.marked.is_visible(), "none yet");
    let path = dir.join("storage-state.json");
    let mut s: gm_core::storage::StorageState = serde_json::from_str(&read(path.clone())).unwrap();
    for (n, date) in [(2usize, "Dec 1, 08:25"), (4, "Dec 8, 09:10")] {
        s.marks.push(gm_core::generations::Mark {
            number: n as u32,
            system: s.systems[n - 1].system.clone(),
            time: 1,
        });
        s.mark_dates.push(date.into());
    }
    s.marked_bytes = Some(5_600_000_000);
    std::fs::write(&path, serde_json::to_string(&s).unwrap()).unwrap();
    crate::storage_page::refresh(&p);
    spin();
    assert!(p.marked.is_visible());
    assert_eq!(
        sub(&p.marked),
        "2 systems, from Dec 1, 08:25 and Dec 8, 09:10. They take 5.6 GB that nothing else needs, and stay until you remove the mark."
    );
    // Removing earlier systems leaves them: 8 went without the marks.
    crate::storage_page::remove_systems(&p, 12);
    let o = finish(&ui);
    assert_eq!(o.message, "Removed 6 earlier systems. Freed 900 MB.");
    // The way to the marks.
    history_fixture(&dir);
    p.show_marked.emit_clicked();
    spin();
    assert_eq!(ui.pages.selected_row(), Some(ui.history_row.clone()));
    let shown = ui.history.nav.visible_page().unwrap();
    assert_eq!(shown.tag().as_deref(), Some("history-earlier"));
    assert!(find_button(shown.upcast_ref(), "history-good-3").is_some());
}

#[gtk::test]
fn removing_earlier_systems_and_cleaning_up_unused_files() {
    let (ui, dir) = st_window("st-remove", |_| {});
    let p = ui.storage.clone();
    crate::storage_page::remove_systems(&p, 12);
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Removed 8 earlier systems. Freed 1.2 GB.");
    assert!(st_calls(&dir).contains("remove-systems 12"));
    settle("the page", || sub(&p.systems).starts_with("11 earlier"));
    assert_eq!(p.status.label(), "Removed 8 earlier systems. Freed 1.2 GB.");
    // Keeping 3 after that; then nothing more at 12.
    ui.apps.last_outcome.replace(None);
    crate::storage_page::remove_systems(&p, 3);
    assert!(finish(&ui).ok);
    settle("the page", || sub(&p.systems).starts_with("2 earlier"));
    // Clean up: the unused files go.
    ui.apps.last_outcome.replace(None);
    crate::storage_page::clean_up(&p);
    let o = finish(&ui);
    assert_eq!(o.message, "Freed 3.4 GB.");
    settle("the page", || sub(&p.unused) == "Nothing to free right now");
    assert!(!p.clean.is_sensitive());
    // A failure says so and changes nothing.
    std::fs::write(
        dir.join("storage-fails"),
        "Not allowed: the password wasn't given.",
    )
    .unwrap();
    ui.apps.last_outcome.replace(None);
    crate::storage_page::remove_systems(&p, 3);
    let o = finish(&ui);
    assert!(!o.ok);
    assert_eq!(o.message, "Not allowed: the password wasn't given.");
    assert!(sub(&p.systems).starts_with("2 earlier"));
}

#[gtk::test]
fn clearing_a_build_folder_and_a_cache_trash_flatpak_and_downloads() {
    let (ui, dir) = st_window("st-clear", |_| {});
    let p = ui.storage.clone();
    let home = dir.join("home");
    let target = home.join("Code/gimbal-manager/target");
    crate::storage_page::clear(&p, &target);
    spin();
    // The contents go; the tag stays, so it's still a cache folder.
    assert!(target.join("CACHEDIR.TAG").exists());
    assert!(!target.join("debug").exists());
    assert_eq!(p.status.label(), "Cleared.");
    crate::storage_page::clear(&p, &home.join(".cache/zen"));
    spin();
    assert!(home.join(".cache/zen").exists() && !home.join(".cache/zen/cache2").exists());
    // Outside home: refused.
    crate::storage_page::clear(&p, &dir);
    spin();
    assert_eq!(
        p.status.label(),
        "Only folders inside your home folder can be cleared."
    );
    // Trash.
    crate::storage_page::empty_trash(&p);
    spin();
    assert_eq!(sub(&p.trash), "Empty");
    assert!(!p.empty.is_sensitive());
    // Flatpak's unused runtimes.
    crate::storage_page::remove_unused_runtimes(&p);
    spin();
    assert_eq!(sub(&p.flatpak), "No unused runtimes");
    assert_eq!(p.status.label(), "Freed 1.6 GB.");
    // Show in Files.
    let file = p.download_rows.borrow()[0].0.clone();
    crate::storage_page::show_in_files(&p, &file);
    let calls = st_calls(&dir);
    assert!(
        calls.contains(&format!("clear {}", target.display())),
        "{calls}"
    );
    assert!(calls.contains("empty-trash"), "{calls}");
    assert!(calls.contains("flatpak-remove-unused --system"), "{calls}");
    assert!(
        calls.contains("show ") && calls.contains("ubuntu.iso"),
        "{calls}"
    );
}

#[gtk::test]
fn freeing_snapshots_and_opening_drives() {
    let (ui, dir) = st_window("st-snap", |_| {});
    let p = ui.storage.clone();
    crate::storage_page::free_snapshots(&p, "models");
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Deleted 1 snapshot. Snapshots now use 1.0 GB.");
    assert!(st_calls(&dir).contains("free-snapshots models"));
    settle("the page", || p.snapshot_rows.borrow().is_empty());
    // Other drives open Settings → Drives.
    let b = find_widget(p.others.upcast_ref(), "storage-open-drives")
        .and_downcast::<gtk::Button>()
        .unwrap();
    b.emit_clicked();
    spin();
    assert_eq!(ui.pages.selected_row(), Some(ui.drives_row.clone()));
    // Without the snapshot tool: no snapshots group or part.
    let mut s: gm_core::storage::StorageState =
        serde_json::from_str(&std::fs::read_to_string(dir.join("storage-state.json")).unwrap())
            .unwrap();
    s.snapshots = None;
    s.findings.clear();
    std::fs::write(
        dir.join("storage-state.json"),
        serde_json::to_string(&s).unwrap(),
    )
    .unwrap();
    crate::storage_page::refresh(&p);
    spin();
    assert!(!p.snapshots.is_visible());
    assert!(
        !p.parts
            .iter()
            .find(|(i, _)| i == "snapshots")
            .unwrap()
            .1
            .is_visible()
    );
}

// M17: Settings → Accessibility.

fn ax_gtk(dir: &std::path::Path) -> gm_core::accessibility::Gtk {
    serde_json::from_str(&std::fs::read_to_string(dir.join("accessibility-gtk.json")).unwrap())
        .unwrap()
}

fn ax_file(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("mango/accessibility.conf")).unwrap_or_default()
}

#[gtk::test]
fn accessibility_writes_gtk_and_mango_and_reads_back() {
    let (ui, _, dir) = window_with_apps("ax", "no-device\n");
    window::show_accessibility(&ui);
    spin();
    assert_eq!(ui.pages.selected_row(), Some(ui.accessibility_row.clone()));
    let p = ui.accessibility.clone();
    // Gimbal's defaults: normal sizes, shake on, animations on.
    assert_eq!(p.text.selected(), 0);
    assert_eq!(p.pointer.selected(), 0);
    assert!(p.shake.is_active() && !p.reduce.is_active() && !p.contrast.is_active());

    p.text.set_selected(2);
    spin();
    assert_eq!(ax_gtk(&dir).text_scale, 1.5);
    p.contrast.set_active(true);
    spin();
    assert!(ax_gtk(&dir).high_contrast);
    // The pointer size goes to both sides.
    p.pointer.set_selected(2);
    spin();
    assert_eq!(ax_gtk(&dir).cursor_size, 48);
    assert!(
        ax_file(&dir).contains("cursor_size=48\n"),
        "{}",
        ax_file(&dir)
    );
    // Reduce animation: GTK's and Mango's.
    p.reduce.set_active(true);
    spin();
    assert!(!ax_gtk(&dir).animations);
    assert!(ax_file(&dir).contains("animations=0\nlayer_animations=0\n"));
    // Shake to find off: Mango's file.
    p.shake.set_active(false);
    spin();
    assert!(ax_file(&dir).contains("cursor_shake=0\n"));
    // Back on, animation back: Gimbal's config decides animation again.
    p.shake.set_active(true);
    p.reduce.set_active(false);
    spin();
    let f = ax_file(&dir);
    assert!(
        f.contains("cursor_shake=1\n") && !f.contains("animations="),
        "{f}"
    );

    // Changed elsewhere: the page shows it next time.
    let mut g = ax_gtk(&dir);
    g.text_scale = 1.25;
    g.high_contrast = false;
    std::fs::write(
        dir.join("accessibility-gtk.json"),
        serde_json::to_string(&g).unwrap(),
    )
    .unwrap();
    crate::accessibility_page::refresh(&p);
    assert_eq!(p.text.selected(), 1);
    assert!(!p.contrast.is_active());

    // A failed save says so and shows what's in effect.
    std::fs::write(
        dir.join("accessibility-fails"),
        "Couldn't save the setting.",
    )
    .unwrap();
    p.pointer.set_selected(3);
    spin();
    assert!(p.status.is_visible());
    assert_eq!(p.status.label(), "Couldn't save the setting.");
    assert_eq!(p.pointer.selected(), 2, "back to what's in effect");
    std::fs::remove_file(dir.join("accessibility-fails")).unwrap();

    // Noctalia's own settings (D17).
    p.noctalia.emit_clicked();
    assert_eq!(
        std::fs::read_to_string(dir.join("accessibility-calls")).unwrap(),
        "noctalia\n"
    );
    assert_vanilla(&ui, "accessibility");
}

// M18: Settings → Privacy.

const PV_MOONLIGHT: &str = "[Context]\nshared=ipc;network;\nsockets=fallback-x11;pulseaudio;wayland;\ndevices=all;\nfilesystems=host-os:ro;xdg-config/kdeglobals:ro;\n";
const PV_ML: &str = "com.moonlight_stream.Moonlight";

fn pv_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    let apps = vec![
        crate::privacy_page::FakeApp {
            id: PV_ML.into(),
            name: "Moonlight".into(),
            permissions: PV_MOONLIGHT.into(),
        },
        crate::privacy_page::FakeApp {
            id: "com.github.tchx84.Flatseal".into(),
            name: "Flatseal".into(),
            permissions: "[Context]\nshared=ipc;\nsockets=wayland;\ndevices=dri;\n".into(),
        },
    ];
    std::fs::write(
        dir.join("privacy-apps.json"),
        serde_json::to_string(&apps).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("recently-used.xbel"),
        "<xbel><bookmark href=\"file:///a\"/><bookmark href=\"file:///b\"/></xbel>",
    )
    .unwrap();
    window::show_privacy(&ui);
    let p = ui.privacy.clone();
    crate::privacy_page::refresh(&p);
    settle("the apps", || p.apps.borrow().len() == 2);
    spin();
    (ui, dir)
}

fn pv_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("privacy-calls")).unwrap_or_default()
}

fn pv_switch(ui: &Ui, id: &str) -> adw::SwitchRow {
    let d = ui.privacy.dialog.borrow().clone().expect("a dialog");
    d.switches.iter().find(|(s, _)| *s == id).unwrap().1.clone()
}

#[gtk::test]
fn privacy_limits_a_sandboxed_app_and_puts_it_back() {
    let (ui, dir) = pv_window("pv-apps");
    let p = ui.privacy.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.privacy_row.clone()));
    let rows: Vec<(String, String)> = p
        .app_rows
        .borrow()
        .iter()
        .map(|(_, r)| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert_eq!(
        rows[0],
        (
            "Moonlight".to_string(),
            "Uses camera and devices, sound and microphone and network".to_string()
        )
    );
    assert_eq!(rows[1].1, "Uses none of these");

    crate::privacy_page::open_app(&p, PV_ML);
    spin();
    for (id, on) in [
        ("devices", true),
        ("sound", true),
        ("network", true),
        ("files", false),
        ("location", false),
        ("background", true),
    ] {
        assert_eq!(pv_switch(&ui, id).is_active(), on, "{id}");
    }
    // Camera off: an override for this person.
    pv_switch(&ui, "devices").set_active(false);
    settle("the override", || {
        pv_calls(&dir).contains("override --nodevice=all")
    });
    settle("the new state", || !p.apps.borrow()[0].permissions.devices);
    spin();
    assert!(!pv_switch(&ui, "devices").is_active());
    assert!(
        p.app_rows.borrow()[0]
            .1
            .subtitle()
            .unwrap_or_default()
            .starts_with("Uses sound and microphone")
    );
    // Location allowed: the permission store.
    pv_switch(&ui, "location").set_active(true);
    settle("the store", || {
        pv_calls(&dir).contains(&format!("store-set location {PV_ML} EXACT,0"))
    });
    settle("location on", || {
        p.apps.borrow()[0].permissions.get("location")
    });
    // Back to the app's own.
    crate::privacy_page::reset_app(&p, PV_ML);
    settle("the reset", || {
        pv_calls(&dir).contains(&format!("reset {PV_ML}"))
    });
    settle("its own again", || {
        let a = &p.apps.borrow()[0].permissions;
        a.devices && !a.get("location")
    });
    spin();
    assert!(pv_switch(&ui, "devices").is_active());
    let d = p.dialog.borrow().clone().unwrap();
    d.dialog.force_close();
    spin();
    assert!(p.dialog.borrow().is_none());
    assert_vanilla(&ui, "privacy");
}

#[gtk::test]
fn privacy_history_trash_cleanup_and_location() {
    let (ui, dir) = pv_window("pv-history");
    let p = ui.privacy.clone();
    assert!(p.remember.is_active());
    assert_eq!(
        p.remember.subtitle().unwrap_or_default(),
        "2 files remembered"
    );
    assert_eq!(p.keep.selected(), 2, "always");
    // Remember off: the key, and Keep greys out.
    p.remember.set_active(false);
    spin();
    let keys: gm_system::privacy::Keys =
        serde_json::from_str(&std::fs::read_to_string(dir.join("privacy-keys.json")).unwrap())
            .unwrap();
    assert!(!keys.remember_recent);
    assert!(!p.keep.is_sensitive());
    p.remember.set_active(true);
    p.keep.set_selected(0);
    spin();
    let keys: gm_system::privacy::Keys =
        serde_json::from_str(&std::fs::read_to_string(dir.join("privacy-keys.json")).unwrap())
            .unwrap();
    assert_eq!((keys.remember_recent, keys.recent_age), (true, 7));
    // Clear history.
    crate::privacy_page::clear_history(&p);
    assert_eq!(
        p.remember.subtitle().unwrap_or_default(),
        "Nothing remembered"
    );
    assert_eq!(
        gm_core::privacy::recent_count(
            &std::fs::read_to_string(dir.join("recently-used.xbel")).unwrap()
        ),
        0
    );
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("recently-used.xbel"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "the list stays private");
    }
    // The Trash cleanup: on at 30 days, then 7, then off.
    let rules = dir.join("user-tmpfiles.d/gimbal-trash.conf");
    assert!(!p.trash.is_active() && !p.trash_days.is_sensitive());
    p.trash.set_active(true);
    spin();
    assert_eq!(
        gm_core::privacy::trash_days(&std::fs::read_to_string(&rules).unwrap()),
        Some(30)
    );
    p.trash_days.set_selected(0);
    spin();
    assert_eq!(
        gm_core::privacy::trash_days(&std::fs::read_to_string(&rules).unwrap()),
        Some(7)
    );
    p.trash.set_active(false);
    spin();
    assert!(!rules.exists());
    // Location.
    assert_eq!(p.location.title(), "Location services are on");
    std::fs::write(dir.join("privacy-location-off"), "").unwrap();
    crate::privacy_page::refresh(&p);
    assert_eq!(p.location.title(), "Location services are off");
    // A failed change says so and shows what's in effect.
    std::fs::write(dir.join("privacy-fails"), "Couldn't save the setting.").unwrap();
    p.trash.set_active(true);
    spin();
    assert!(
        p.status.is_visible(),
        "label {:?} fails file there: {} trash {}",
        p.status.label(),
        dir.join("privacy-fails").exists(),
        p.trash.is_active()
    );
    assert_eq!(p.status.label(), "Couldn't save the setting.");
    assert!(!p.trash.is_active());
}

// M19: Settings → Startup apps.

const SU_PRINT: &str = "[Desktop Entry]\nName=Print Queue Applet\nExec=system-config-printer-applet\nType=Application\nIcon=printer\nNotShowIn=KDE;GNOME;\n";
const SU_DISKS: &str = "[Desktop Entry]\nType=Application\nName=Disks notices\nExec=gsd-disk-utility-notify\nX-GNOME-Autostart-enabled=false\n";
const SU_KEYRING: &str = "[Desktop Entry]\nType=Application\nName=Secret Storage Service\nExec=gnome-keyring-daemon --start --components=secrets\n";
const SU_KDE: &str =
    "[Desktop Entry]\nType=Application\nName=KDE thing\nExec=kthing\nOnlyShowIn=KDE;\n";
const SU_TEXT: &str = "[Desktop Entry]\nType=Application\nName=Gimbal Text\nExec=gimbal-text %F\nIcon=io.github.kcanady21.GimbalText\n";

fn su_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    let system = dir.join("startup-system");
    std::fs::create_dir_all(&system).unwrap();
    for (f, t) in [
        ("print-applet.desktop", SU_PRINT),
        (
            "org.gnome.SettingsDaemon.DiskUtilityNotify.desktop",
            SU_DISKS,
        ),
        ("gnome-keyring-secrets.desktop", SU_KEYRING),
        ("kthing.desktop", SU_KDE),
    ] {
        std::fs::write(system.join(f), t).unwrap();
    }
    std::fs::write(
        dir.join("startup-running"),
        "app-print\\x2dapplet@autostart.service\n",
    )
    .unwrap();
    let apps = vec![gm_system::startup::App {
        id: "io.github.kcanady21.GimbalText.desktop".into(),
        name: "Gimbal Text".into(),
        text: SU_TEXT.into(),
    }];
    std::fs::write(
        dir.join("startup-apps.json"),
        serde_json::to_string(&apps).unwrap(),
    )
    .unwrap();
    window::show_startup(&ui);
    let p = ui.startup.clone();
    crate::startup_page::refresh(&p);
    spin();
    (ui, dir)
}

fn su_rows(ui: &Ui) -> Vec<(String, String, bool)> {
    ui.startup
        .rows
        .borrow()
        .iter()
        .map(|r| {
            (
                r.row.title().to_string(),
                r.row.subtitle().unwrap_or_default().to_string(),
                r.switch.is_active(),
            )
        })
        .collect()
}

fn su_row(ui: &Ui, name: &str) -> Rc<crate::startup_page::StartRow> {
    ui.startup
        .rows
        .borrow()
        .iter()
        .find(|r| r.row.title() == name)
        .cloned()
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn su_reloads(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join("startup-calls"))
        .unwrap_or_default()
        .lines()
        .filter(|l| *l == "daemon-reload")
        .count()
}

#[gtk::test]
fn startup_lists_turns_off_delays_adds_and_removes() {
    let (ui, dir) = su_window("su-list");
    let p = ui.startup.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.startup_row.clone()));
    // Gimbal's own (the keyring) and the KDE-only entry aren't listed; the
    // print applet is running; Disks' own switch says off but it starts.
    assert_eq!(
        su_rows(&ui),
        vec![
            (
                "Disks notices".to_string(),
                gm_core::startup::GNOME_DISABLED_NOTE.to_string(),
                true
            ),
            (
                "Print Queue Applet".to_string(),
                "Starts at login · Running".to_string(),
                true
            ),
        ]
    );
    assert!(su_row(&ui, "Print Queue Applet").remove.is_none());

    // A system entry off: an override in the person's folder.
    let over = dir.join("startup-person/print-applet.desktop");
    su_row(&ui, "Print Queue Applet").switch.set_active(false);
    settle("the override", || over.exists());
    spin();
    let text = std::fs::read_to_string(&over).unwrap();
    assert!(text.contains("Hidden=true"), "{text}");
    assert_eq!(su_reloads(&dir), 1);
    let r = su_row(&ui, "Print Queue Applet");
    assert!(!r.switch.is_active());
    assert_eq!(
        r.row.subtitle().unwrap_or_default(),
        "Doesn't start at login"
    );
    // Back on: the override goes.
    r.switch.set_active(true);
    settle("the override gone", || !over.exists());
    spin();
    assert!(su_row(&ui, "Print Queue Applet").switch.is_active());
    assert_eq!(su_reloads(&dir), 2);

    // Disks: off here writes Hidden=true, which does stop it.
    let disks = dir.join("startup-person/org.gnome.SettingsDaemon.DiskUtilityNotify.desktop");
    su_row(&ui, "Disks notices").switch.set_active(false);
    settle("Disks off", || disks.exists());
    spin();
    assert_eq!(
        su_row(&ui, "Disks notices")
            .row
            .subtitle()
            .unwrap_or_default(),
        "Doesn't start at login"
    );
    su_row(&ui, "Disks notices").switch.set_active(true);
    settle("Disks back", || !disks.exists());
    spin();

    // Start later: 30 seconds, then right away.
    let dropin = dir
        .join("startup-units")
        .join("app-print\\x2dapplet@autostart.service.d")
        .join("gimbal-delay.conf");
    let r = su_row(&ui, "Print Queue Applet");
    r.delays
        .iter()
        .find(|(s, _)| *s == 30)
        .unwrap()
        .1
        .emit_clicked();
    spin();
    assert_eq!(
        gm_core::startup::dropin_delay(&std::fs::read_to_string(&dropin).unwrap()),
        Some(30)
    );
    assert_eq!(
        su_row(&ui, "Print Queue Applet")
            .row
            .subtitle()
            .unwrap_or_default(),
        "Starts 30 seconds after login · Running"
    );
    let r = su_row(&ui, "Print Queue Applet");
    r.delays
        .iter()
        .find(|(s, _)| *s == 0)
        .unwrap()
        .1
        .emit_clicked();
    spin();
    assert!(!dropin.exists());
    assert!(!dropin.parent().unwrap().exists());

    // Add an app: its file copied to the person's folder.
    crate::startup_page::open_add(&p);
    spin();
    let d = p.adding.borrow().clone().expect("the dialog");
    assert_eq!(d.rows.borrow().len(), 1);
    d.search.set_text("zzz");
    settle("the search", || !d.rows.borrow()[0].1.is_visible());
    d.search.set_text("text");
    settle("the search", || d.rows.borrow()[0].1.is_visible());
    d.rows.borrow()[0].1.emit_activate();
    spin();
    assert!(p.adding.borrow().is_none(), "the dialog closes");
    let own = dir.join("startup-person/io.github.kcanady21.GimbalText.desktop");
    assert!(
        std::fs::read_to_string(&own)
            .unwrap()
            .contains("Exec=gimbal-text")
    );
    let r = su_row(&ui, "Gimbal Text");
    assert!(r.switch.is_active() && r.remove.is_some());
    assert_eq!(r.row.subtitle().unwrap_or_default(), "Starts at login");
    // The person's own off: the key in their file, still listed.
    r.switch.set_active(false);
    settle("Hidden in their file", || {
        std::fs::read_to_string(&own)
            .unwrap()
            .contains("Hidden=true")
    });
    spin();
    let r = su_row(&ui, "Gimbal Text");
    assert!(!r.switch.is_active());
    r.switch.set_active(true);
    settle("Hidden gone", || {
        !std::fs::read_to_string(&own).unwrap().contains("Hidden")
    });
    spin();
    // A delay, then Remove takes the file and the drop-in.
    let r = su_row(&ui, "Gimbal Text");
    r.delays
        .iter()
        .find(|(s, _)| *s == 10)
        .unwrap()
        .1
        .emit_clicked();
    spin();
    let text_dropin = dir
        .join("startup-units")
        .join("app-io.github.kcanady21.GimbalText@autostart.service.d")
        .join("gimbal-delay.conf");
    assert!(text_dropin.exists());
    su_row(&ui, "Gimbal Text")
        .remove
        .clone()
        .unwrap()
        .emit_clicked();
    spin();
    assert!(!own.exists() && !text_dropin.exists());
    assert!(
        ui.startup
            .rows
            .borrow()
            .iter()
            .all(|r| r.row.title() != "Gimbal Text")
    );

    // A failed change says so and shows what's in effect.
    std::fs::write(dir.join("startup-fails"), "Couldn't save the startup app.").unwrap();
    su_row(&ui, "Print Queue Applet").switch.set_active(false);
    spin();
    assert!(p.status.is_visible());
    assert_eq!(p.status.label(), "Couldn't save the startup app.");
    assert!(su_row(&ui, "Print Queue Applet").switch.is_active());
    assert!(!over.exists());
    assert_vanilla(&ui, "startup apps");
}

// M20: Settings → Appearance.

const AP_CURSOR: &[u8] =
    include_bytes!("../../../tests/fixtures/xcursor/bibata-modern-ice-left_ptr-24");

fn ap_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    let icons = dir.join("appearance-icons");
    for theme in ["Bibata-Modern-Ice", "Bibata-Original-Amber"] {
        std::fs::create_dir_all(icons.join(theme).join("cursors")).unwrap();
        std::fs::write(icons.join(theme).join("cursors/left_ptr"), AP_CURSOR).unwrap();
    }
    // An icon theme with no pointers isn't listed.
    std::fs::create_dir_all(icons.join("Adwaita/scalable")).unwrap();
    // The wallpaper: a small picture.
    let wall = dir.join("wall.png");
    let px = glib::Bytes::from(&[90u8, 60, 160, 255].repeat(16));
    gtk::gdk::MemoryTexture::new(4, 4, gtk::gdk::MemoryFormat::R8g8b8a8, &px, 16)
        .save_to_png(&wall)
        .unwrap();
    let n = gm_core::appearance::Noctalia {
        mode: "dark".into(),
        colors: "wallpaper m3-content".into(),
        wallpaper: wall.to_string_lossy().into_owned(),
    };
    std::fs::write(
        dir.join("appearance-noctalia.json"),
        serde_json::to_string(&n).unwrap(),
    )
    .unwrap();
    window::show_appearance(&ui);
    crate::appearance_page::refresh(&ui.appearance);
    spin();
    (ui, dir)
}

fn ap_keys(dir: &std::path::Path) -> gm_core::appearance::Keys {
    std::fs::read_to_string(dir.join("appearance-keys.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn ap_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("appearance-calls")).unwrap_or_default()
}

fn ap_pointers(ui: &Ui) -> Vec<(String, String, bool)> {
    ui.appearance
        .pointer_rows
        .borrow()
        .iter()
        .map(|(n, r, check)| (n.clone(), r.title().to_string(), check.is_visible()))
        .collect()
}

#[gtk::test]
fn appearance_fonts_pointer_buttons_and_noctalia() {
    let (ui, dir) = ap_window("ap-all");
    let p = ui.appearance.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.appearance_row.clone()));
    // Style, from Noctalia.
    assert_eq!(p.mode.subtitle().unwrap_or_default(), "Dark");
    assert_eq!(
        p.colors.subtitle().unwrap_or_default(),
        "From your wallpaper"
    );
    assert_eq!(p.wallpaper.subtitle().unwrap_or_default(), "wall.png");
    assert!(p.wallpaper_pic.paintable().is_some());
    p.change_style.emit_clicked();
    p.change_wallpaper.emit_clicked();
    assert_eq!(ap_calls(&dir), "noctalia appearance\nnoctalia wallpaper\n");
    // The pointers: Gimbal's first and checked, with previews.
    assert_eq!(
        ap_pointers(&ui),
        vec![
            (
                "Bibata-Modern-Ice".to_string(),
                "Modern, white (Gimbal's choice)".to_string(),
                true
            ),
            (
                "Bibata-Original-Amber".to_string(),
                "Original, amber".to_string(),
                false
            ),
        ]
    );
    // Fonts: Gimbal's, no way back needed.
    assert!(!p.fonts_reset.is_visible());
    let font = |id: &str| {
        p.fonts
            .iter()
            .find(|(i, _, _)| *i == id)
            .unwrap()
            .2
            .font_desc()
            .unwrap()
            .to_str()
            .to_string()
    };
    assert_eq!(font("font"), "Adwaita Sans 11");
    assert_eq!(font("monospace"), "Adwaita Mono 11");
    // A font changed through its button.
    p.fonts[0]
        .2
        .set_font_desc(&gtk::pango::FontDescription::from_string(
            "Liberation Serif 13",
        ));
    spin();
    assert_eq!(ap_keys(&dir).font, "Liberation Serif 13");
    assert_eq!(ap_keys(&dir).document_font, "Adwaita Sans 12");
    assert!(p.fonts_reset.is_visible());
    p.fonts_reset.emit_activate();
    spin();
    assert_eq!(ap_keys(&dir).font, "Adwaita Sans 11");
    assert!(ap_calls(&dir).contains("reset font-name document-font-name monospace-font-name"));
    assert!(!p.fonts_reset.is_visible());
    assert_eq!(font("font"), "Adwaita Sans 11");

    // Your fonts: a font file added (another kind skipped), then removed.
    let src = dir.join("downloads");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("Mine.ttf"), "not really a font").unwrap();
    std::fs::write(src.join("notes.txt"), "x").unwrap();
    crate::appearance_page::add_font_files(&p, &[src.join("Mine.ttf"), src.join("notes.txt")]);
    assert!(dir.join("fonts/Mine.ttf").exists());
    assert!(!dir.join("fonts/notes.txt").exists());
    assert!(ap_calls(&dir).contains("fc-cache"));
    assert!(p.fonts_note.is_visible());
    assert_eq!(p.own_rows.borrow().len(), 1);
    assert!(p.own_rows.borrow()[0].1.title().contains("Mine.ttf"));
    crate::appearance_page::add_font_files(&p, &[src.join("notes.txt")]);
    assert_eq!(
        p.status.label(),
        "Those aren't font files (.ttf, .otf, .ttc)."
    );
    let remove = p.own_rows.borrow()[0].2.clone();
    remove.emit_clicked();
    assert!(!dir.join("fonts/Mine.ttf").exists());
    assert!(p.own_rows.borrow().is_empty());
    assert!(!p.status.is_visible());

    // A pointer chosen: Mango's file, X11 apps' file and the key.
    let mango = dir.join("mango/appearance.conf");
    let env = dir.join("environment.d/gimbal-pointer.conf");
    let amber = p.pointer_rows.borrow()[1].1.clone();
    amber.emit_activate();
    spin();
    assert!(
        std::fs::read_to_string(&mango)
            .unwrap()
            .contains("cursor_theme=Bibata-Original-Amber\n")
    );
    assert!(
        std::fs::read_to_string(&env)
            .unwrap()
            .contains("XCURSOR_THEME=Bibata-Original-Amber\n")
    );
    assert_eq!(ap_keys(&dir).cursor_theme, "Bibata-Original-Amber");
    assert_eq!(
        ap_pointers(&ui).iter().map(|x| x.2).collect::<Vec<_>>(),
        vec![false, true]
    );
    // Back to Gimbal's: all three go.
    let ice = p.pointer_rows.borrow()[0].1.clone();
    ice.emit_activate();
    spin();
    assert!(!mango.exists() && !env.exists());
    assert_eq!(ap_keys(&dir).cursor_theme, "Bibata-Modern-Ice");
    assert!(ap_calls(&dir).contains("reset cursor-theme"));
    assert!(ap_pointers(&ui)[0].2);

    // Title bar buttons: Minimize off, then on the left, then back.
    assert!(p.minimize.is_active() && p.maximize.is_active());
    assert_eq!(p.side.selected(), 0);
    p.minimize.set_active(false);
    spin();
    assert_eq!(ap_keys(&dir).button_layout, "appmenu:maximize,close");
    p.side.set_selected(1);
    spin();
    assert_eq!(ap_keys(&dir).button_layout, "close,maximize,appmenu:");
    p.side.set_selected(0);
    p.minimize.set_active(true);
    spin();
    assert_eq!(
        ap_keys(&dir).button_layout,
        "appmenu:minimize,maximize,close"
    );

    // A failed change says so and shows what's in effect.
    std::fs::write(dir.join("appearance-fails"), "Couldn't save the setting.").unwrap();
    p.maximize.set_active(false);
    spin();
    assert!(p.status.is_visible());
    assert_eq!(p.status.label(), "Couldn't save the setting.");
    assert!(p.maximize.is_active());
    assert_eq!(
        ap_keys(&dir).button_layout,
        "appmenu:minimize,maximize,close"
    );

    // Noctalia not running: the rows say so and its buttons are off.
    std::fs::remove_file(dir.join("appearance-noctalia.json")).unwrap();
    crate::appearance_page::refresh(&p);
    assert_eq!(
        p.mode.subtitle().unwrap_or_default(),
        "Noctalia isn't running"
    );
    assert!(!p.change_style.is_sensitive() && !p.change_wallpaper.is_sensitive());
    assert_vanilla(&ui, "appearance");
}

// M25: Flatpak apps follow Noctalia's style.

#[gtk::test]
fn appearance_flatpak_apps_follow_the_style() {
    let (ui, dir) = ap_window("ap-flatpak");
    let p = ui.appearance.clone();
    let global = dir.join("flatpak-overrides").join("global");
    let settings = dir.join("gimbal").join(gm_core::theming::FILE_NAME);
    // No file: on (what --apply-theming writes at login is the same).
    assert!(p.flatpak_theme.is_active());
    assert_eq!(
        p.flatpak_theme.subtitle().unwrap_or_default(),
        gm_core::theming::FLATPAK_NOTE
    );
    // Someone else's entry in the override stays through off and on.
    std::fs::create_dir_all(global.parent().unwrap()).unwrap();
    std::fs::write(
        &global,
        "[Context]\nfilesystems=home;xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;\n",
    )
    .unwrap();
    p.flatpak_theme.set_active(false);
    spin();
    assert_eq!(
        std::fs::read_to_string(&global).unwrap(),
        "[Context]\nfilesystems=home;\n"
    );
    assert!(!gm_system::theming::read_settings(&settings).flatpak);
    p.flatpak_theme.set_active(true);
    spin();
    assert_eq!(
        std::fs::read_to_string(&global).unwrap(),
        "[Context]\nfilesystems=home;xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;\n"
    );
    assert!(ap_calls(&dir).ends_with("flatpak-theme off\nflatpak-theme on\n"));
    // A folder the person blocked themselves: left alone, and said.
    std::fs::write(&global, "[Context]\nfilesystems=!xdg-config/gtk-4.0;\n").unwrap();
    crate::appearance_page::refresh(&p);
    assert!(
        p.flatpak_theme
            .subtitle()
            .unwrap_or_default()
            .contains("~/.config/gtk-4.0")
    );
    // A failed save: the switch goes back and the page says why.
    std::fs::write(dir.join("appearance-fails"), "Couldn't save the setting.").unwrap();
    p.flatpak_theme.set_active(false);
    spin();
    assert!(p.flatpak_theme.is_active());
    assert_eq!(p.status.label(), "Couldn't save the setting.");
    assert_vanilla(&ui, "appearance");
}

// M28: Settings → Graphics & gaming.

/// A machine like Kyle's desktop: the AI card (03:00.0) has the screens,
/// the boot card (11:00.0) has none, and Mango still draws on 11:00.0.
fn gr_fixture(dir: &std::path::Path) {
    let w = |p: std::path::PathBuf, v: &str| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, v).unwrap();
    };
    for (n, pci, boot, busy, render, conn) in [
        (1, "0000:03:00.0", "0", "12", "renderD128", Some("DP-2")),
        (2, "0000:11:00.0", "1", "3", "renderD129", None),
    ] {
        let dev = dir.join("devices").join(pci);
        for (f, v) in [
            ("vendor", "0x1002"),
            ("device", "0x744c"),
            ("boot_vga", boot),
            ("gpu_busy_percent", busy),
            ("mem_info_vram_used", "1073741824"),
            ("mem_info_vram_total", "21458059264"),
            ("hwmon/hwmon1/temp1_input", "50000"),
            ("hwmon/hwmon1/temp1_label", "edge"),
            ("hwmon/hwmon1/power1_average", "30000000"),
        ] {
            w(dev.join(f), v);
        }
        std::fs::create_dir_all(dev.join("drm").join(render)).unwrap();
        let card = dir.join("drm").join(format!("card{n}"));
        std::fs::create_dir_all(&card).unwrap();
        std::os::unix::fs::symlink(&dev, card.join("device")).unwrap();
        if let Some(k) = conn {
            w(
                dir.join("drm").join(format!("card{n}-{k}")).join("status"),
                "connected\n",
            );
        }
    }
    let line = |slot: &str| {
        format!(
            "{slot} \"VGA compatible controller\" \"Advanced Micro Devices, Inc. [AMD/ATI]\" \"Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]\" -rcc -p00 \"XFX Limited\" \"Device 7905\"\n"
        )
    };
    w(
        dir.join("lspci.txt"),
        &(line("0000:03:00.0") + &line("0000:11:00.0")),
    );
    w(
        dir.join("vainfo-renderD128.txt"),
        "      VAProfileH264Main : VAEntrypointVLD\n      VAProfileAV1Profile0 : VAEntrypointVLD\n      VAProfileAV1Profile0 : VAEntrypointEncSlice\n",
    );
    w(dir.join("x-mesa-26.3.1/lib/libGLX_mesa.so.0"), "");
    std::fs::create_dir_all(dir.join("opengl-driver/lib")).unwrap();
    std::os::unix::fs::symlink(
        dir.join("x-mesa-26.3.1/lib/libGLX_mesa.so.0"),
        dir.join("opengl-driver/lib/libGLX_mesa.so.0"),
    )
    .unwrap();
    w(dir.join("proc/100/comm"), "mango\n");
    std::fs::create_dir_all(dir.join("proc/100/fd")).unwrap();
    std::os::unix::fs::symlink("/dev/dri/renderD129", dir.join("proc/100/fd/5")).unwrap();
    w(
        dir.join("proc/100/fdinfo/5"),
        "drm-pdev:\t0000:11:00.0\ndrm-engine-gfx:\t1000 ns\n",
    );
}

fn gr_dialog(ui: &Ui) -> adw::AlertDialog {
    ui.graphics
        .dialog
        .borrow()
        .clone()
        .expect("the switch popup")
}

#[gtk::test]
fn graphics_cards_the_desktop_card_and_gaming() {
    let (ui, _, dir) = window_with_apps("gr-all", "no-device\n");
    gr_fixture(&dir);
    window::show_graphics(&ui);
    let p = ui.graphics.clone();
    crate::graphics_page::refresh(&p);
    spin();
    assert_eq!(ui.pages.selected_row(), Some(ui.graphics_row.clone()));
    // Two of the same card stay apart by slot.
    let cards: Vec<(String, String)> = p
        .cards
        .borrow()
        .iter()
        .map(|r| {
            (
                r.expander.title().to_string(),
                r.expander.subtitle().to_string(),
            )
        })
        .collect();
    assert_eq!(cards.len(), 2);
    assert!(cards[0].0.starts_with("Slot 03:00.0: "), "{}", cards[0].0);
    assert_eq!(cards[0].1, "Screens: DP-2");
    assert_eq!(cards[1].1, "No screens connected");
    assert_eq!(
        p.cards.borrow()[0].now.subtitle().unwrap_or_default(),
        "Busy 12% · Memory 1 GB of 20 GB · 50 °C · 30 W"
    );
    // Live: a new value at the next tick.
    std::fs::write(dir.join("devices/0000:03:00.0/gpu_busy_percent"), "77").unwrap();
    crate::graphics_page::tick(&p);
    assert!(
        p.cards.borrow()[0]
            .now
            .subtitle()
            .unwrap_or_default()
            .starts_with("Busy 77%")
    );
    let mut ws = Vec::new();
    all_widgets(ui.graphics.root.upcast_ref(), &mut ws);
    let texts: Vec<String> = ws
        .iter()
        .filter_map(|w| w.downcast_ref::<adw::ActionRow>())
        .map(|r| r.subtitle().unwrap_or_default().to_string())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t == "Mesa 26.3.1 · RADV (Vulkan), radeonsi (OpenGL)"),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|t| t == "Plays H.264, AV1 · records AV1"),
        "{texts:?}"
    );

    // The desktop draws on 11:00.0 but the screens are on 03:00.0.
    assert!(p.desktop_group.is_visible());
    assert_eq!(p.choice.selected(), 0);
    assert!(
        p.drawing
            .subtitle()
            .unwrap_or_default()
            .starts_with("Slot 11:00.0: ")
    );
    assert!(p.switch_cards.is_visible());
    assert!(
        p.drawing.title().contains("Your screens are on"),
        "{}",
        p.drawing.title()
    );
    // Switch cards… asks first; Cancel does nothing.
    p.switch_cards.emit_clicked();
    let d = gr_dialog(&ui);
    assert!(
        d.heading()
            .unwrap_or_default()
            .starts_with("Switch the desktop to ")
    );
    assert_eq!(
        d.heading().unwrap_or_default(),
        "Switch the desktop to the card in slot 03:00.0?"
    );
    let body = d.body().to_lowercase();
    assert!(
        body.contains("apps and windows will close") && body.contains("computer keeps running")
    );
    assert!(!body.contains("restart") && !body.contains("reboot"));
    d.emit_by_name::<()>("response", &[&"cancel"]);
    spin();
    assert!(!dir.join("switch-calls").exists());
    assert!(!dir.join("gimbal/graphics.json").exists());
    // A named card, Next time I log in: saved only.
    p.choice.set_selected(2);
    gr_dialog(&ui).emit_by_name::<()>("response", &[&"later"]);
    spin();
    assert!(
        std::fs::read_to_string(dir.join("gimbal/graphics.json"))
            .unwrap()
            .contains("pci-0000:11:00.0")
    );
    assert!(!dir.join("switch-calls").exists());
    assert_eq!(p.choice.selected(), 2);
    // The AI card, Close apps and switch: saved and asked of the session.
    p.choice.set_selected(1);
    gr_dialog(&ui).emit_by_name::<()>("response", &[&"switch"]);
    spin();
    assert_eq!(
        std::fs::read_to_string(dir.join("switch-calls")).unwrap(),
        "pci-0000:03:00.0\n"
    );
    // Back to automatic, then Cancel: the choice goes back as it was.
    p.choice.set_selected(0);
    gr_dialog(&ui).emit_by_name::<()>("response", &[&"cancel"]);
    spin();
    assert_eq!(p.choice.selected(), 1);
    // A refused switch is said.
    std::fs::write(
        dir.join("switch-fails"),
        "The session couldn't switch cards.",
    )
    .unwrap();
    p.switch_cards.emit_clicked();
    gr_dialog(&ui).emit_by_name::<()>("response", &[&"switch"]);
    spin();
    assert_eq!(p.status.label(), "The session couldn't switch cards.");

    // Gaming: Steam's switches wait for Steam.
    assert!(!p.overlay.is_sensitive());
    assert_eq!(
        p.overlay.subtitle().unwrap_or_default(),
        "Set up Steam first, from the Store."
    );
    assert!(!p.gamemode_launch.is_visible());
    p.gamemode.set_active(true);
    assert!(finish(&ui).ok);
    let g = gm_core::graphics::GamingFile::parse(
        &std::fs::read_to_string(dir.join("gaming.json")).unwrap(),
    )
    .unwrap();
    assert!(g.gamemode && !g.overlay);
    crate::graphics_page::refresh(&p);
    assert!(p.gamemode_launch.is_visible());
    std::fs::write(
        dir.join("apps.json"),
        r#"{"version":1,"recipes":[{"id":"steam","users":["kyle"]}]}"#,
    )
    .unwrap();
    crate::graphics_page::refresh(&p);
    assert!(p.overlay.is_sensitive());
    p.overlay.set_active(true);
    assert!(finish(&ui).ok);
    let g = gm_core::graphics::GamingFile::parse(
        &std::fs::read_to_string(dir.join("gaming.json")).unwrap(),
    )
    .unwrap();
    assert!(g.gamemode && g.overlay);
    assert_vanilla(&ui, "graphics");
}

// M26: Settings → Firewall.

const FW_OPEN: &str = r#"{"opened":[
  {"module":"/nix/store/x-source/nixos/modules/services/networking/ssh/sshd.nix","tcp":[[22,22]]},
  {"module":"/nix/store/x-source/nixos/modules/services/networking/avahi-daemon.nix","udp":[[5353,5353]]}
]}"#;

const FW_PLACES: &str = r#"[
  {"settings":"/s/1","name":"Smores","wifi":true,"zone":"","active":true},
  {"settings":"/s/2","name":"eduroam","wifi":true,"zone":""},
  {"settings":"/s/3","name":"Wired connection 1","wifi":false,"zone":"gimbal-home"}
]"#;

fn fw_file(dir: &std::path::Path) -> gm_core::firewall::FirewallFile {
    std::fs::read_to_string(dir.join("firewall.json"))
        .ok()
        .and_then(|t| gm_core::firewall::FirewallFile::parse(&t).ok())
        .unwrap_or_default()
}

#[gtk::test]
fn firewall_openings_and_home_networks() {
    use gm_core::firewall::Where;
    let (ui, _, dir) = window_with_apps("fw-all", "no-device\n");
    std::fs::write(dir.join("firewall-open.json"), FW_OPEN).unwrap();
    std::fs::write(dir.join("firewall-places.json"), FW_PLACES).unwrap();
    window::show_firewall(&ui);
    let p = ui.firewall.clone();
    crate::firewall_page::refresh(&p);
    spin();
    assert_eq!(ui.pages.selected_row(), Some(ui.firewall_row.clone()));
    // Gimbal's own openings, in words. SSH isn't from Sharing here: this
    // computer's own settings (FW8).
    let sys: Vec<(String, String)> = p
        .system_rows
        .borrow()
        .iter()
        .map(|r| {
            (
                r.title().to_string(),
                r.subtitle().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert_eq!(sys[0].0, "Remote login (SSH)");
    assert!(
        sys[0]
            .1
            .starts_with("TCP 22 · Turned on by this computer's own settings"),
        "{}",
        sys[0].1
    );
    assert_eq!(sys[1].0, "Finding printers and devices");
    assert_eq!(sys[1].1, "UDP 5353 · On every network.");
    // From Sharing: it says where to change it.
    std::fs::write(dir.join("sharing.json"), "{\"ssh\":true}").unwrap();
    crate::firewall_page::refresh(&p);
    assert!(
        p.system_rows.borrow()[0]
            .subtitle()
            .unwrap_or_default()
            .ends_with("Change it in Sharing.")
    );

    // This network and the home networks.
    assert_eq!(p.this_home.subtitle().unwrap_or_default(), "Smores (Wi-Fi)");
    assert!(!p.this_home.is_active());
    let homes: Vec<(String, bool)> = p
        .home_rows
        .borrow()
        .iter()
        .map(|(_, r)| (r.title().to_string(), r.is_active()))
        .collect();
    assert_eq!(
        homes,
        vec![
            ("Smores".to_string(), false),
            ("eduroam".to_string(), false),
            ("Wired connection 1".to_string(), true)
        ]
    );
    p.this_home.set_active(true);
    spin();
    assert!(p.home_rows.borrow()[0].1.is_active());
    let edu = p.home_rows.borrow()[1].1.clone();
    edu.set_active(true);
    spin();
    let edu = p.home_rows.borrow()[1].1.clone();
    edu.set_active(false);
    spin();
    assert_eq!(
        std::fs::read_to_string(dir.join("firewall-zone-calls")).unwrap(),
        "Smores home\neduroam home\neduroam other\n"
    );
    // A refused change is said.
    std::fs::write(
        dir.join("firewall-zone-fails"),
        "Couldn't change the network.",
    )
    .unwrap();
    let wired = p.home_rows.borrow()[2].1.clone();
    wired.set_active(false);
    spin();
    assert_eq!(p.status.label(), "Couldn't change the network.");
    std::fs::remove_file(dir.join("firewall-zone-fails")).unwrap();

    // Openings: a preset from the dialog, home only.
    let d = crate::firewall_page::add_dialog(&p);
    let mut ws = Vec::new();
    all_widgets(&d.child().unwrap(), &mut ws);
    let named = |n: &str| ws.iter().find(|w| w.widget_name() == n).cloned().expect(n);
    named("fw-preset-kde-connect")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    assert!(finish(&ui).ok);
    let f = fw_file(&dir);
    assert_eq!(f.openings.len(), 1);
    assert_eq!(f.openings[0].name, "KDE Connect");
    assert_eq!(f.openings[0].place, Where::Home);
    crate::firewall_page::refresh(&p);
    assert_eq!(
        p.own_rows.borrow()[0].0.subtitle().unwrap_or_default(),
        "TCP and UDP 1714–1764"
    );
    // A custom one on every network; a bad port is said in the dialog.
    let d = crate::firewall_page::add_dialog(&p);
    let mut ws = Vec::new();
    all_widgets(&d.child().unwrap(), &mut ws);
    let named = |n: &str| ws.iter().find(|w| w.widget_name() == n).cloned().expect(n);
    assert!(
        ws.iter()
            .all(|w| w.widget_name() != "fw-preset-kde-connect"),
        "already open"
    );
    named("fw-dialog-where")
        .downcast::<adw::ComboRow>()
        .unwrap()
        .set_selected(1);
    named("fw-dialog-name")
        .downcast::<adw::EntryRow>()
        .unwrap()
        .set_text("Web");
    let tcp = named("fw-dialog-tcp").downcast::<adw::EntryRow>().unwrap();
    tcp.set_text("80, web");
    let go = named("fw-dialog-open")
        .downcast::<adw::ButtonRow>()
        .unwrap();
    go.emit_by_name::<()>("activated", &[]);
    let error = named("fw-dialog-error").downcast::<gtk::Label>().unwrap();
    assert!(error.is_visible());
    assert!(error.label().contains("“web”"), "{}", error.label());
    tcp.set_text("8080");
    go.emit_by_name::<()>("activated", &[]);
    assert!(finish(&ui).ok);
    let f = fw_file(&dir);
    assert_eq!(f.openings.len(), 2);
    assert_eq!(f.openings[1].tcp, vec![[8080, 8080]]);
    assert_eq!(f.openings[1].place, Where::Everywhere);
    crate::firewall_page::refresh(&p);
    // KDE Connect to every network, then removed.
    p.own_rows.borrow()[0].1.set_selected(1);
    assert!(finish(&ui).ok);
    assert_eq!(fw_file(&dir).openings[0].place, Where::Everywhere);
    crate::firewall_page::refresh(&p);
    p.own_rows.borrow()[0].2.emit_clicked();
    assert!(finish(&ui).ok);
    let f = fw_file(&dir);
    assert_eq!(f.openings.len(), 1);
    assert_eq!(f.openings[0].name, "Web");
    // A failed change keeps the file and says why.
    std::fs::write(
        dir.join("firewall-job-fails"),
        "Couldn't change the firewall.",
    )
    .unwrap();
    crate::firewall_page::refresh(&p);
    p.own_rows.borrow()[0].2.emit_clicked();
    assert!(!finish(&ui).ok);
    assert_eq!(fw_file(&dir).openings.len(), 1);
    assert_eq!(p.status.label(), "Couldn't change the firewall.");
    assert_vanilla(&ui, "firewall");
}

// M21: Settings → Sharing.

const SH_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFDhEGK6sX3kcgDQj3sOWDT0VCqberu6JEQ7SjjhbK7w gimbal-nixvm";
const SH_KEY2: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhv desktop";

fn sh_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, _, dir) = window_with_apps(name, "no-device\n");
    std::fs::write(
        dir.join("sharing-state.json"),
        "{\"ssh\":true,\"folders\":false,\"remote-desktop\":false}",
    )
    .unwrap();
    std::fs::write(dir.join("hostname"), "kyle-framework\n").unwrap();
    std::fs::write(dir.join("sharing-addresses"), "192.168.1.3\n").unwrap();
    std::fs::create_dir_all(dir.join("ssh")).unwrap();
    std::fs::write(dir.join("ssh/authorized_keys"), format!("{SH_KEY}\n")).unwrap();
    std::fs::write(dir.join("ssh/system_keys"), format!("{SH_KEY2}\n")).unwrap();
    window::show_sharing(&ui);
    crate::sharing_page::refresh(&ui.sharing);
    spin();
    (ui, dir)
}

fn sh_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("sharing-calls")).unwrap_or_default()
}

fn sh_dialog(ui: &Ui) -> Rc<crate::sharing_page::Dialog> {
    ui.sharing.dialog.borrow().clone().expect("a dialog")
}

/// The open remote desktop sign-in dialog (M34).
fn rd_dialog(ui: &Ui) -> Rc<crate::remote_signin::SignInDialog> {
    ui.sharing
        .sign_in_dialog
        .borrow()
        .clone()
        .expect("a sign-in dialog")
}

/// Types a new sign-in into the dialog and presses its button.
fn rd_type(d: &crate::remote_signin::SignInDialog, user: &str, password: &str, again: &str) {
    d.user.set_text(user);
    d.password.set_text(password);
    d.again.set_text(again);
    d.ok.emit_clicked();
    spin();
}

/// The stand-in Sunshine with a sign-in (the password's SHA-256, as
/// `remote_signin` keeps it).
fn rd_state(dir: &std::path::Path, user: &str, password: &str) {
    let check = glib::compute_checksum_for_string(glib::ChecksumType::Sha256, password).unwrap();
    std::fs::write(
        dir.join("sunshine_state.json"),
        serde_json::json!({"username": user, "check": check.as_str()}).to_string(),
    )
    .unwrap();
}

/// Sharing with remote desktop on and Sunshine signed in as alice.
fn rd_window(name: &str) -> (Rc<Ui>, PathBuf) {
    let (ui, dir) = sh_window(name);
    std::fs::write(
        dir.join("sharing-state.json"),
        "{\"ssh\":true,\"folders\":false,\"remote-desktop\":true}",
    )
    .unwrap();
    rd_state(&dir, "alice", "Horse-Staple-91");
    std::fs::write(
        dir.join("sunshine-paired.json"),
        "{\"named_certs\":[{\"name\":\"Desktop\",\"uuid\":\"A1\"}],\"status\":true}",
    )
    .unwrap();
    crate::sharing_page::refresh(&ui.sharing);
    spin();
    (ui, dir)
}

fn paired_titles(p: &crate::sharing_page::SharingPage) -> Vec<String> {
    p.paired
        .borrow()
        .iter()
        .map(|(_, r, _)| r.title().to_string())
        .collect()
}

#[gtk::test]
fn sharing_ssh_keys_folders_and_remote_desktop() {
    use std::os::unix::fs::PermissionsExt;
    let (ui, dir) = sh_window("sh-all");
    let p = ui.sharing.clone();
    assert_eq!(ui.pages.selected_row(), Some(ui.sharing_row.clone()));
    // This computer.
    assert_eq!(
        p.name.subtitle().unwrap_or_default(),
        "kyle-framework · kyle-framework.local"
    );
    assert_eq!(p.addresses.subtitle().unwrap_or_default(), "192.168.1.3");
    assert_eq!(
        p.firewall.subtitle().unwrap_or_default(),
        "Open to your network: remote login."
    );
    // Remote login on (the machine's own), with its key.
    assert!(p.ssh.is_active() && p.connect.is_visible());
    let me = glib::user_name().to_string_lossy().into_owned();
    assert_eq!(
        p.connect.subtitle().unwrap_or_default(),
        format!("ssh {me}@kyle-framework.local")
    );
    let key_titles = |p: &crate::sharing_page::SharingPage| -> Vec<String> {
        p.keys
            .borrow()
            .iter()
            .map(|(_, r, _)| r.title().to_string())
            .collect()
    };
    assert_eq!(key_titles(&p), vec!["ed25519 · gimbal-nixvm"]);
    assert_eq!(
        p.keys_group.description().unwrap_or_default(),
        "The public keys that may log in as you. 1 more key comes from this computer's configuration."
    );
    assert!(!p.folders.is_active() && !p.folders_group.is_visible());
    assert!(!p.desktop.is_active() && !p.desktop_group.is_visible());

    // A key: a bad one refused in the dialog, a good one added (private
    // file), then the first removed.
    crate::sharing_page::open_key_dialog(&p);
    spin();
    crate::sharing_page::add_key(&p, "hello there");
    let d = sh_dialog(&ui);
    assert!(d.error.is_visible());
    assert!(d.error.label().starts_with("That isn't an SSH public key"));
    crate::sharing_page::add_key(&p, SH_KEY);
    assert_eq!(d.error.label(), "That key is already there.");
    crate::sharing_page::add_key(&p, SH_KEY2);
    spin();
    assert!(p.dialog.borrow().is_none(), "the dialog closes");
    assert_eq!(
        key_titles(&p),
        vec!["ed25519 · gimbal-nixvm", "ed25519 · desktop"]
    );
    let keys = dir.join("ssh/authorized_keys");
    assert_eq!(
        std::fs::metadata(&keys).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(dir.join("ssh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let remove = p.keys.borrow()[0].2.clone();
    remove.emit_clicked();
    assert_eq!(key_titles(&p), vec!["ed25519 · desktop"]);
    assert_eq!(
        std::fs::read_to_string(&keys).unwrap(),
        format!("{SH_KEY2}\n")
    );

    // Remote login off: gimbald.
    p.ssh.set_active(false);
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Sharing: Remote login off.");
    let file = |d: &std::path::Path| {
        gm_core::sharing::SharingFile::parse(
            &std::fs::read_to_string(d.join("sharing.json")).unwrap(),
        )
        .unwrap()
    };
    assert_eq!(file(&dir).ssh, Some(false));
    assert!(!p.ssh.is_active() && !p.connect.is_visible());
    assert_eq!(
        p.firewall.subtitle().unwrap_or_default(),
        "Nothing is open to your network."
    );

    // Shared folders on; the sharing password (twice, then gimbald).
    ui.apps.last_outcome.replace(None);
    p.folders.set_active(true);
    assert!(finish(&ui).ok);
    assert_eq!(file(&dir).folders, Some(true));
    assert_eq!(file(&dir).ssh, Some(false), "kept");
    assert!(p.folders_group.is_visible());
    crate::sharing_page::open_password_dialog(&p);
    spin();
    crate::sharing_page::set_password(&p, "share-pass-1", "share-pass-2");
    assert_eq!(
        sh_dialog(&ui).error.label(),
        "The two passwords aren't the same."
    );
    ui.apps.last_outcome.replace(None);
    crate::sharing_page::set_password(&p, "share-pass-1", "share-pass-1");
    let o = finish(&ui);
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Your sharing password is set.");
    assert!(sh_calls(&dir).contains("sharing password (12 characters)"));
    assert!(!sh_calls(&dir).contains("share-pass-1"));

    // A folder shared read only, then Can change, then stopped.
    let folder = dir.join("Public Stuff");
    std::fs::create_dir_all(&folder).unwrap();
    crate::sharing_page::share_folder(&p, &folder);
    let shares = |d: &std::path::Path| {
        gm_core::sharing::parse_shares(
            &std::fs::read_to_string(d.join("usershares")).unwrap_or_default(),
        )
    };
    assert_eq!(shares(&dir).len(), 1);
    assert_eq!(shares(&dir)[0].name, "Public-Stuff");
    assert!(!shares(&dir)[0].can_change);
    {
        let rows = p.shares.borrow();
        assert_eq!(rows[0].1.title(), "Public-Stuff");
        assert!(
            rows[0]
                .1
                .subtitle()
                .unwrap_or_default()
                .ends_with("smb://kyle-framework.local/Public-Stuff")
        );
        assert_eq!(rows[0].2.selected(), 0);
    }
    let access = p.shares.borrow()[0].2.clone();
    access.set_selected(1);
    spin();
    assert!(shares(&dir)[0].can_change);
    assert!(sh_calls(&dir).contains("share Public-Stuff Everyone:F"));
    let stop = p.shares.borrow()[0].3.clone();
    stop.emit_clicked();
    assert!(shares(&dir).is_empty());
    assert!(p.shares.borrow().is_empty());

    // Remote desktop on: it asks for its own sign-in first (M34 SI1), made
    // once Sunshine runs; a waiting device paired with its PIN (a short one
    // and a wrong one refused) without asking again; then forgotten.
    ui.apps.last_outcome.replace(None);
    p.desktop.set_active(true);
    spin();
    let d = rd_dialog(&ui);
    rd_type(&d, "alice", "Horse-Staple-91", "Horse-Staple-91");
    assert!(finish(&ui).ok);
    spin();
    assert!(
        sh_calls(&dir).contains("sunshine start\nsunshine sign-in alice"),
        "{}",
        sh_calls(&dir)
    );
    assert!(!sh_calls(&dir).contains("Horse-Staple-91"));
    assert!(!sh_calls(&dir).contains("keyring store"), "not ticked");
    assert_eq!(p.sign_in_row.subtitle().unwrap_or_default(), "alice");
    assert_eq!(p.sign_in_button.label().unwrap_or_default(), "Change…");
    assert!(p.desktop_group.is_visible());
    assert!(p.paired.borrow().is_empty());
    std::fs::write(
        dir.join("sunshine-waiting.json"),
        "{\"pairings\":[{\"id\":\"0123456789abcdef0123456789abcdef\",\"name\":\"Pixel\"}]}",
    )
    .unwrap();
    std::fs::write(dir.join("sunshine-pin"), "4321").unwrap();
    p.pair.emit_by_name::<()>("activated", &[]);
    spin();
    assert!(
        ui.sharing.sign_in_dialog.borrow().is_none(),
        "known: not asked"
    );
    let d = sh_dialog(&ui);
    assert_eq!(d.waiting_label.label(), "Pixel is asking to pair.");
    assert!(d.ok.is_sensitive());
    assert_eq!(d.second.text(), "Pixel");
    crate::sharing_page::pair_device(&p, "12", "Pixel");
    assert_eq!(
        d.error.label(),
        "The PIN is the four numbers Moonlight shows."
    );
    crate::sharing_page::pair_device(&p, "1111", "Pixel");
    spin();
    assert_eq!(
        d.error.label(),
        "Sunshine said no. Check the PIN and try again."
    );
    crate::sharing_page::pair_device(&p, "4321", "Kyle's phone");
    spin();
    assert!(p.dialog.borrow().is_none());
    let paired: Vec<String> = p
        .paired
        .borrow()
        .iter()
        .map(|(_, r, _)| r.title().to_string())
        .collect();
    assert_eq!(paired, vec!["Kyle's phone"]);
    let forget = p.paired.borrow()[0].2.clone();
    forget.emit_clicked();
    spin();
    assert!(p.paired.borrow().is_empty());
    assert!(sh_calls(&dir).contains("forget uuid-0123456789abcdef0123456789abcdef"));
    p.web.emit_clicked();
    assert!(sh_calls(&dir).contains("open https://localhost:47990"));
    assert_eq!(
        p.firewall.subtitle().unwrap_or_default(),
        "Open to your network: shared folders and remote desktop."
    );
    assert_vanilla(&ui, "sharing");

    // Failures say so: the page's own change, then gimbald's.
    std::fs::write(dir.join("sharing-fails"), "Samba said: no.").unwrap();
    crate::sharing_page::share_folder(&p, &folder);
    assert_eq!(p.status.label(), "Samba said: no.");
    assert!(shares(&dir).is_empty());
    std::fs::write(
        dir.join("sharing-job-fails"),
        "Couldn't change sharing. Nothing was changed.",
    )
    .unwrap();
    ui.apps.last_outcome.replace(None);
    p.desktop.set_active(false);
    assert!(!finish(&ui).ok);
    assert!(p.desktop.is_active());
    assert_eq!(
        p.status.label(),
        "Couldn't change sharing. Nothing was changed."
    );
}

// M22: Settings → Appearance → Windows.

fn wn_file(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("mango/appearance.conf")).unwrap_or_default()
}

fn wn_slider(ui: &Ui, key: &str) -> Rc<crate::windows_group::Slider> {
    ui.appearance
        .windows
        .sliders
        .iter()
        .find(|s| s.key == key)
        .cloned()
        .unwrap()
}

fn wn_outer(ui: &Ui, m: gm_core::appearance::OuterMode) -> gtk::ToggleButton {
    ui.appearance
        .windows
        .outer_buttons
        .iter()
        .find(|(x, _)| *x == m)
        .unwrap()
        .1
        .clone()
}

fn wn_layout(ui: &Ui, name: &str) -> gtk::ToggleButton {
    ui.appearance
        .windows
        .layouts
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap()
        .1
        .clone()
}

#[gtk::test]
fn appearance_windows_borders_gaps_see_through_and_layout() {
    use gm_core::appearance::OuterMode;
    let (ui, dir) = ap_window("wn-all");
    let w = ui.appearance.windows.clone();
    let has = |line: &str| wn_file(&dir).lines().any(|l| l == line);
    // As Gimbal ships it: nothing written.
    assert_eq!(wn_slider(&ui, "border").scale.value(), 5.0);
    assert_eq!(wn_slider(&ui, "border").value.label(), "5 px");
    assert_eq!(wn_slider(&ui, "radius").scale.value(), 10.0);
    assert!(wn_outer(&ui, OuterMode::Pairs).is_active());
    assert!(wn_slider(&ui, "top_bottom").row.is_visible());
    assert_eq!(wn_slider(&ui, "top_bottom").scale.value(), 2.0);
    assert_eq!(wn_slider(&ui, "left_right").scale.value(), 10.0);
    assert!(!wn_slider(&ui, "all").row.is_visible() && !wn_slider(&ui, "top").row.is_visible());
    assert!(!wn_slider(&ui, "inner_v").row.is_visible());
    assert!(!w.see_behind.is_active() && !w.blur.is_visible());
    assert!(wn_layout(&ui, "dwindle").is_active());
    assert!(w.layout_words.label().starts_with("Each new window splits"));
    assert!(!w.reset.is_visible());
    assert!(!dir.join("mango/appearance.conf").exists());

    // Sliders: the preview follows at once, the file once it settles.
    let border = wn_slider(&ui, "border");
    border.scale.set_value(12.0);
    border.scale.set_value(3.0);
    border.scale.set_value(0.0);
    assert_eq!(border.value.label(), "0 px");
    assert!(w.reset.is_visible());
    assert!(!dir.join("mango/appearance.conf").exists(), "not yet");
    settle("the slider's write", || has("border_px=0"));
    assert_eq!(wn_file(&dir).matches("border_px").count(), 1);

    // Each side: four sliders, then values.
    wn_outer(&ui, OuterMode::Sides).set_active(true);
    spin();
    for k in ["top", "bottom", "left", "right"] {
        assert!(wn_slider(&ui, k).row.is_visible(), "{k}");
    }
    assert!(!wn_slider(&ui, "top_bottom").row.is_visible());
    assert!(has("# Gimbal Manager windows: outer=sides inner=same"));
    wn_slider(&ui, "top").scale.set_value(40.0);
    wn_slider(&ui, "bottom").scale.set_value(0.0);
    wn_slider(&ui, "right").scale.set_value(80.0);
    crate::windows_group::flush(&w);
    for line in [
        "gap_outer_top=40",
        "gap_outer_bottom=0",
        "gap_outer_left=10",
        "gap_outer_right=80",
    ] {
        assert!(has(line), "{line}: {}", wn_file(&dir));
    }
    // The same all round keeps the top value.
    wn_outer(&ui, OuterMode::Same).set_active(true);
    spin();
    assert!(wn_slider(&ui, "all").row.is_visible());
    assert_eq!(wn_slider(&ui, "all").scale.value(), 40.0);
    assert!(has("gap_outer_horizontal=40") && has("gap_outer_vertical=40"));
    assert!(!wn_file(&dir).contains("gap_outer_top"));
    // Top & bottom, left & right.
    wn_outer(&ui, OuterMode::Pairs).set_active(true);
    wn_slider(&ui, "left_right").scale.set_value(25.0);
    crate::windows_group::flush(&w);
    assert!(has("gap_outer_horizontal=25") && has("gap_outer_vertical=40"));

    // Between windows, across and down.
    w.inner_separate.set_active(true);
    spin();
    assert!(wn_slider(&ui, "inner_v").row.is_visible());
    assert_eq!(
        wn_slider(&ui, "inner_h").row.title(),
        "Gaps between windows, across"
    );
    wn_slider(&ui, "inner_h").scale.set_value(20.0);
    crate::windows_group::flush(&w);
    assert!(has("gap_inner_horizontal=20") && !wn_file(&dir).contains("gap_inner_vertical"));
    assert!(has("# Gimbal Manager windows: outer=pairs inner=separate"));

    // One window plain.
    w.single.set_active(true);
    spin();
    assert!(has("smart_gaps=1") && has("no_border_when_single=1"));

    // See-through: what's behind, then clear, then back to the wallpaper.
    w.see_behind.set_active(true);
    spin();
    assert!(has("blur_optimized=0") && w.blur.is_visible() && w.blur.is_active());
    w.blur.set_active(false);
    spin();
    assert!(has("blur=0"));
    w.see_behind.set_active(false);
    spin();
    assert!(!wn_file(&dir).contains("blur") && !w.blur.is_visible());

    // The default layout, from the pictures (one behind More layouts).
    wn_layout(&ui, "traditional").set_active(true);
    spin();
    assert!(has("tag_rule=id:*,layout_name:traditional"));
    assert!(
        w.layout_words
            .label()
            .contains("Every workspace switches to it now.")
    );
    assert!(!w.more_box.is_visible());
    w.more.set_active(true);
    assert!(w.more_box.is_visible());
    wn_layout(&ui, "vertical_deck").set_active(true);
    spin();
    assert!(has("tag_rule=id:*,layout_name:vertical_deck"));
    assert!(!wn_layout(&ui, "traditional").is_active());

    // The pointer's line and the window lines live side by side.
    let amber = ui.appearance.pointer_rows.borrow()[1].1.clone();
    amber.emit_activate();
    spin();
    assert!(has("cursor_theme=Bibata-Original-Amber") && has("border_px=0"));

    // Read back from the file as it is.
    crate::appearance_page::refresh(&ui.appearance);
    assert_eq!(wn_slider(&ui, "left_right").scale.value(), 25.0);
    assert!(w.inner_separate.is_active() && w.single.is_active());
    assert!(wn_layout(&ui, "vertical_deck").is_active());

    // A failed write says so and shows what's in the file.
    std::fs::write(dir.join("appearance-fails"), "Couldn't save the setting.").unwrap();
    w.single.set_active(false);
    spin();
    assert_eq!(ui.appearance.status.label(), "Couldn't save the setting.");
    assert!(w.single.is_active());

    // Back to Gimbal's window look: the window lines go, the pointer stays.
    crate::windows_group::reset_look(&w);
    spin();
    assert!(!w.reset.is_visible());
    let t = wn_file(&dir);
    assert!(t.contains("cursor_theme=Bibata-Original-Amber"));
    for k in [
        "border_px",
        "gap_",
        "tag_rule",
        "smart_gaps",
        "Gimbal Manager windows",
    ] {
        assert!(!t.contains(k), "{k} in {t}");
    }
    assert!(wn_layout(&ui, "dwindle").is_active());
    assert_vanilla(&ui, "appearance windows");
}

// M23: an app that added itself through the Background portal.

#[gtk::test]
fn startup_shows_apps_that_added_themselves() {
    let (ui, dir) = su_window("su-portal");
    std::fs::create_dir_all(dir.join("startup-person")).unwrap();
    std::fs::write(
        dir.join("startup-person/org.example.Chat.desktop"),
        "[Desktop Entry]\nType=Application\nName=org.example.Chat\nExec=flatpak run --command=chat org.example.Chat\nX-Flatpak=org.example.Chat\n",
    )
    .unwrap();
    crate::startup_page::refresh(&ui.startup);
    spin();
    let r = su_row(&ui, "org.example.Chat");
    assert_eq!(
        r.row.subtitle().unwrap_or_default(),
        "Added by the app · Starts at login"
    );
    assert!(r.remove.is_some(), "the person's own: Remove");
    assert_vanilla(&ui, "startup apps, portal");
}

// M24: Settings → Export & restore.

fn ex_flow(ui: &Ui) -> Rc<crate::export_page::Flow> {
    ui.export.flow.borrow().clone().expect("a dialog")
}

fn ex_widget(ui: &Ui, name: &str) -> Option<gtk::Widget> {
    let flow = ex_flow(ui);
    let w = flow.stack.visible_child()?;
    find_widget(&w, name)
}

#[gtk::test]
fn export_then_restore_from_the_page() {
    let (ui, _, dir) = window_with_apps("ex", "no-device\n");
    let home = dir.join("home");
    for (f, t) in [
        ("Documents/thesis.odt", "thesis"),
        (".config/zen/profiles.ini", "[Profile0]\n"),
        (".cache/thumb.png", "cache"),
        ("Music/song.ogg", "la"),
    ] {
        std::fs::create_dir_all(home.join(f).parent().unwrap()).unwrap();
        std::fs::write(home.join(f), t).unwrap();
    }
    std::fs::write(
        dir.join("keyboard.json"),
        "{\"version\":1,\"layout\":\"us\",\"variant\":\"workman\"}\n",
    )
    .unwrap();
    let usb = dir.join("usb");
    std::fs::create_dir_all(&usb).unwrap();
    std::fs::write(
        dir.join("export-drives.json"),
        format!(
            "[{{\"name\":\"USB stick\",\"path\":\"{}\",\"fsType\":\"ext4\"}}]",
            usb.display()
        ),
    )
    .unwrap();
    crate::window::show_export(&ui);
    spin();
    assert!(!ui.export.waiting.is_visible());
    assert!(!ui.export.report.is_visible());

    // Export… to the USB stick, every folder.
    ui.export.export.emit_by_name::<()>("activated", &[]);
    settle("the drive list", || ex_widget(&ui, "ex-drive").is_some());
    ex_widget(&ui, "ex-drive")
        .unwrap()
        .emit_by_name::<()>("activated", &[]);
    settle("the folders", || ex_widget(&ui, "ex-go").is_some());
    let go = ex_widget(&ui, "ex-go").unwrap();
    settle("Export can go", || go.is_sensitive());
    let space = ex_widget(&ui, "ex-space")
        .and_downcast::<gtk::Label>()
        .unwrap();
    assert!(space.label().starts_with("Up to "), "{}", space.label());
    // A password that doesn't match stops it.
    let flow = ex_flow(&ui);
    {
        let st = flow.export_state.borrow();
        let (sw, a, b) = st.password.as_ref().unwrap();
        sw.set_active(true);
        a.set_text("one");
        b.set_text("two");
    }
    spin();
    assert!(!go.is_sensitive());
    flow.export_state
        .borrow()
        .password
        .as_ref()
        .unwrap()
        .0
        .set_active(false);
    spin();
    assert!(go.is_sensitive());
    go.downcast_ref::<gtk::Button>().unwrap().emit_clicked();
    settle("the export", || ex_widget(&ui, "ex-done").is_some());
    let export = std::fs::read_dir(&usb)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("Gimbal export – "))
        })
        .expect("an export folder");
    assert!(export.join("home.tar.zst").is_file());
    assert!(export.join("choices/keyboard.json").is_file());
    flow.dialog.force_close();
    spin();
    assert!(ui.export.flow.borrow().is_none());

    // Restore… from it.
    ui.export.restore.emit_by_name::<()>("activated", &[]);
    settle("the export is found", || {
        ex_widget(&ui, "ex-found-export").is_some()
    });
    ex_widget(&ui, "ex-found-export")
        .unwrap()
        .emit_by_name::<()>("activated", &[]);
    settle("what comes over", || ex_widget(&ui, "ex-also").is_some());
    let go = ex_widget(&ui, "ex-go").unwrap();
    assert!(go.is_sensitive());
    go.downcast_ref::<gtk::Button>().unwrap().emit_clicked();
    settle("the staging", || {
        ui.export
            .flow
            .borrow()
            .as_ref()
            .and_then(|f| f.stack.visible_child())
            .is_some_and(|w| find_widget(&w, "ex-restart-now").is_some())
    });
    let calls = std::fs::read_to_string(dir.join("restore-calls")).unwrap_or_default();
    assert!(calls.contains("keyboard.json"), "{calls}");
    assert!(
        dir.join("restored-keyboard.json").is_file(),
        "gimbald's stand-in got the file"
    );
    let staged = home.join(".local/share/gimbal-restore/staged");
    assert_eq!(
        std::fs::read_to_string(staged.join("Documents/thesis.odt")).unwrap(),
        "thesis"
    );
    assert!(!staged.join(".cache").exists());
    ex_flow(&ui).dialog.force_close();
    spin();
    // The page says it's waiting for the restart.
    crate::export_page::refresh(&ui.export);
    assert!(ui.export.waiting.is_visible());
    assert!(find_widget(ui.export.waiting.upcast_ref(), "ex-restart").is_some());
    // Restore… again is refused while one waits.
    ui.export.restore.emit_by_name::<()>("activated", &[]);
    assert!(ui.export.flow.borrow().is_none());
    assert!(ui.export.status.label().contains("already waiting"));

    // The restart (gimbal-client finish-restore), then the report.
    gm_system::restore::finish_restore(&home).unwrap().unwrap();
    crate::export_page::refresh(&ui.export);
    assert!(!ui.export.waiting.is_visible());
    assert!(ui.export.report.is_visible());
    let summary = ui.export.report.description().unwrap_or_default();
    assert!(summary.starts_with("Brought over from "), "{summary}");
    assert!(summary.contains("items of your home folder"), "{summary}");
    assert!(find_widget(ui.export.report.upcast_ref(), "ex-clear").is_some());
    assert!(
        !home
            .join(".config/autostart/gimbal-restore-report.desktop")
            .exists(),
        "shown once"
    );
    assert_vanilla(&ui, "export & restore");
    find_widget(ui.export.report.upcast_ref(), "ex-clear")
        .unwrap()
        .emit_by_name::<()>("activated", &[]);
    spin();
    assert!(!ui.export.report.is_visible());
    assert!(!home.join(".local/share/gimbal-restore").exists());
}

/// `gimbal-manager --windows` (Handoff 14): Settings → Appearance, scrolled
/// down so the Windows group is at the top.
#[gtk::test]
fn windows_option_opens_appearance_at_the_windows_group() {
    let (ui, _dir) = ap_window("wn-option");
    ui.tabs.set_visible_child_name("store");
    ui.window.set_default_size(900, 600);
    ui.window.present();
    spin();
    window::show_windows(&ui);
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("settings"));
    assert_eq!(ui.pages.selected_row(), Some(ui.appearance_row.clone()));
    let group = ui.appearance.windows.group.clone();
    let scrolled = group
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
        .expect("the page scrolls");
    settle("the page to scroll", || {
        scrolled.vadjustment().value() > 0.0
    });
    let child = scrolled.child().unwrap();
    settle("the Windows group to reach the top", || {
        let y = group
            .compute_point(&child, &gtk::graphene::Point::new(0.0, 0.0))
            .map(|p| p.y())
            .unwrap_or(f32::MAX);
        (0.0..=40.0).contains(&y)
    });
}

// ------------------------------------------------------------ M29 welcome

fn welcome_for(ui: &Rc<Ui>) -> Rc<crate::welcome::Welcome> {
    let app = ui
        .window
        .application()
        .and_downcast::<adw::Application>()
        .unwrap();
    let w = crate::welcome::build(&app, ui);
    w.window.present();
    spin();
    w
}

fn visible_tag(w: &crate::welcome::Welcome) -> String {
    w.nav
        .visible_page()
        .and_then(|p| p.tag())
        .map(|t| t.to_string())
        .unwrap_or_default()
}

fn wl_button(w: &crate::welcome::Welcome, name: &str) -> gtk::Button {
    find_button(w.window.upcast_ref(), name).unwrap_or_else(|| panic!("no button {name}"))
}

fn wl_check(w: &crate::welcome::Welcome, id: &str) -> gtk::CheckButton {
    w.rows
        .borrow()
        .iter()
        .find(|r| r.app.id == id)
        .map(|r| r.check.clone())
        .unwrap()
}

#[gtk::test]
fn the_welcome_walks_through_its_pages_and_installs_the_ticked_apps() {
    let (ui, _, dir) = window_with_apps_then("welcome-walk", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    assert!(w.walking.get());
    assert_eq!(visible_tag(&w), "welcome");
    assert!(w.show_at_login.is_active(), "on by default");
    wl_button(&w, "wl-next-welcome").emit_clicked();
    assert_eq!(visible_tag(&w), "internet");
    assert!(w.online_line.label().contains("connected"));
    // Skip on every page goes on without doing the step.
    wl_button(&w, "wl-skip-internet").emit_clicked();
    assert_eq!(visible_tag(&w), "restore");
    wl_button(&w, "wl-next-restore").emit_clicked();
    assert_eq!(visible_tag(&w), "choices");
    wl_button(&w, "wl-next-choices").emit_clicked();
    assert_eq!(visible_tag(&w), "apps");
    // Nothing ticked: Skip.
    assert_eq!(w.install.label().as_deref(), Some("Skip"));
    wl_check(&w, "firefox").set_active(true);
    wl_check(&w, "steam").set_active(true);
    wl_check(&w, "claude").set_active(true);
    wl_check(&w, "kdenlive").set_active(true);
    assert_eq!(w.install.label().as_deref(), Some("Install 4 apps"));
    w.install.emit_clicked();
    // The welcome moves on while they install.
    assert_eq!(visible_tag(&w), "tour");
    settle("the installs", || !w.installing.get());
    let apps = gm_core::apps::Apps::parse(
        std::fs::read_to_string(dir.join("apps.json"))
            .ok()
            .as_deref(),
    )
    .unwrap();
    assert!(apps.nix("firefox").is_some());
    assert!(apps.recipe("steam").is_some());
    assert!(apps.deb("claude-desktop").is_some());
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap();
    // One gimbald call for the system's apps, the .deb as a file.
    assert!(
        calls.contains("install-many recipe:steam:latest,nix:firefox:latest files 1"),
        "{calls}"
    );
    assert!(calls.contains("flatpak org.kde.kdenlive"), "{calls}");
    assert!(
        w.done_line.label().starts_with("4 apps installed"),
        "{}",
        w.done_line.label()
    );
    wl_button(&w, "wl-next-tour").emit_clicked();
    assert_eq!(visible_tag(&w), "done");
    // Back on the apps page they're ticked, greyed and marked.
    crate::welcome::refresh_apps(&w);
    let firefox = wl_check(&w, "firefox");
    assert!(firefox.is_active() && !firefox.is_sensitive());
    wl_button(&w, "wl-finish").emit_clicked();
    spin();
    assert!(!w.window.is_visible());
    let f = crate::welcome::read_file(&dir.join("welcome.json"));
    assert!(f.walked && f.show_at_login);
}

#[gtk::test]
fn the_welcome_names_an_app_that_didnt_install() {
    let (ui, _, dir) = window_with_apps_then("welcome-fail", "no-device\n", |dir| {
        std::fs::write(dir.join("welcome-fail-zoom"), "").unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "zoom").set_active(true);
    wl_check(&w, "vlc").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    settle("the installs", || !w.installing.get());
    assert_eq!(w.done_line.label(), "1 app installed, Zoom didn't.");
    let state = w
        .states
        .borrow()
        .iter()
        .find(|(id, _, _)| *id == "zoom")
        .map(|(_, _, l)| l.label().to_string())
        .unwrap();
    assert!(state.starts_with("Didn't install"), "{state}");
    let _ = dir;
}

#[gtk::test]
fn offline_the_apps_cant_be_ticked_and_it_says_why() {
    let (ui, _, _) = window_with_apps_then("welcome-offline", "no-device\n", |dir| {
        std::fs::write(dir.join("offline"), "").unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    assert!(w.offline_note.is_visible());
    assert!(!wl_check(&w, "firefox").is_sensitive());
    wl_button(&w, "wl-connect").emit_clicked();
    assert_eq!(visible_tag(&w), "internet");
    assert!(w.online_line.label().contains("not connected"));
}

#[gtk::test]
fn search_filters_the_apps_and_their_groups() {
    let (ui, _, _) = window_with_apps_then("welcome-search", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    w.search.set_text("slicer");
    settle("the filter", || {
        w.rows
            .borrow()
            .iter()
            .filter(|r| r.row.is_visible())
            .count()
            == 1
    });
    let groups = w.groups.borrow();
    let shown: Vec<_> = groups
        .iter()
        .filter(|(_, g)| g.is_visible())
        .map(|(g, _)| *g)
        .collect();
    assert_eq!(shown, [gm_core::starter_apps::Group::Creative]);
    drop(groups);
    // A second search, and an empty one, after ticking.
    wl_check(&w, "orca-slicer").set_active(true);
    w.search.set_text("sync");
    let visible = |w: &crate::welcome::Welcome| {
        w.rows
            .borrow()
            .iter()
            .filter(|r| r.row.is_visible())
            .map(|r| r.app.id)
            .collect::<Vec<_>>()
    };
    settle("the second filter", || {
        visible(&w) == ["joplin", "syncthing"]
    });
    w.search.set_text("");
    settle("everything back", || {
        visible(&w).len() == gm_core::starter_apps::LIST.len()
    });
}

#[gtk::test]
fn show_at_login_off_is_saved_and_the_next_time_opens_on_home() {
    let (ui, _, dir) = window_with_apps_then("welcome-switch", "no-device\n", |dir| {
        std::fs::write(dir.join("welcome.json"), r#"{"walked":true}"#).unwrap();
        std::fs::write(
            dir.join("CHANGELOG.md"),
            "# Gimbal OS\n\n## Dec 8, 2026 · 0.38.0\n\n- **Welcome** at login.\n",
        )
        .unwrap();
    });
    let w = welcome_for(&ui);
    assert!(!w.walking.get());
    assert_eq!(visible_tag(&w), "home");
    assert!(w.whats_new_badge.is_visible(), "the release is new");
    w.show_at_login.set_active(false);
    assert!(!crate::welcome::read_file(&dir.join("welcome.json")).show_at_login);
    // A part from home comes back to home.
    wl_button(&w, "wl-home-tour").emit_clicked();
    assert_eq!(visible_tag(&w), "tour");
    wl_button(&w, "wl-next-tour").emit_clicked();
    assert_eq!(visible_tag(&w), "home");
    // What's new marks the release seen.
    wl_button(&w, "wl-home-whats-new").emit_clicked();
    spin();
    assert_eq!(
        crate::welcome::read_file(&dir.join("welcome.json")).seen_release,
        "Dec 8, 2026 · 0.38.0"
    );
    assert!(!w.whats_new_badge.is_visible());
    if let Some(d) = w.window.visible_dialog() {
        d.force_close();
    }
    // Turned back on from the welcome itself.
    w.show_at_login.set_active(true);
    assert!(crate::welcome::read_file(&dir.join("welcome.json")).show_at_login);
}

#[gtk::test]
fn the_tour_uses_the_persons_own_keys_and_show_me_opens_the_real_thing() {
    let (ui, _, dir) = window_with_apps_then("welcome-tour", "no-device\n", |dir| {
        std::fs::write(
            dir.join(gm_core::shortcuts::DEFAULTS_NAME),
            "bind=SUPER,space,spawn,noctalia msg panel-toggle launcher\nbind=SUPER,slash,spawn,gimbal-manager --shortcuts\n",
        )
        .unwrap();
    });
    let w = welcome_for(&ui);
    let words = |i: usize| {
        let mut all = Vec::new();
        all_widgets(w.carousel.upcast_ref(), &mut all);
        all.iter()
            .find(|x| x.widget_name() == format!("wl-card-words-{i}"))
            .and_then(|x| x.downcast_ref::<gtk::Label>())
            .map(|l| l.label().to_string())
            .unwrap()
    };
    assert!(words(1).contains("Super"), "{}", words(1));
    assert!(words(5).contains("shows every shortcut"), "{}", words(5));
    assert_eq!(w.carousel.n_pages(), 6);
    wl_button(&w, "wl-show-windows").emit_clicked();
    assert_eq!(ui.pages.selected_row(), Some(ui.appearance_row.clone()));
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap();
    assert!(calls.contains("show windows"));
}

#[gtk::test]
fn about_has_whats_new_and_the_welcome() {
    let (ui, _, dir) = window_with_apps_then("welcome-about", "no-device\n", |dir| {
        std::fs::write(
            dir.join("CHANGELOG.md"),
            "## Dec 8, 2026 · 0.38.0\n\n- New.\n\n## Dec 7, 2026 · 0.37.0\n\n- Old.\n",
        )
        .unwrap();
    });
    window::show_about(&ui);
    spin();
    ui.about.whats_new.emit_clicked();
    spin();
    let d = ui.window.visible_dialog().expect("What's new");
    assert_eq!(d.widget_name(), "whats-new");
    let mut all = Vec::new();
    all_widgets(d.upcast_ref(), &mut all);
    let exp = |i: usize| {
        all.iter()
            .find(|x| x.widget_name() == format!("wl-release-{i}"))
            .and_then(|x| x.downcast_ref::<gtk::Expander>())
            .map(|e| e.is_expanded())
            .unwrap()
    };
    assert!(exp(0) && !exp(1), "the newest open, older folded");
    d.force_close();
    assert_eq!(
        crate::welcome::read_file(&dir.join("welcome.json")).seen_release,
        "Dec 8, 2026 · 0.38.0"
    );
    assert_eq!(ui.about.welcome.title(), "Welcome & tour…");
}

#[gtk::test]
fn with_ai_off_the_welcome_has_only_the_ai_switch() {
    let (ui, _, _) = window_with_apps_then("welcome-vanilla", "no-device\n", |_| {});
    assert!(!ui.agents.enabled.is_active());
    let w = welcome_for(&ui);
    for tag in crate::welcome::WALK {
        crate::welcome::open_part(&w, tag);
        let mut widgets = Vec::new();
        all_widgets(w.window.upcast_ref(), &mut widgets);
        let ai_row: &gtk::Widget = w.ai.upcast_ref();
        for x in widgets {
            if x == *ai_row || x.is_ancestor(ai_row) {
                continue;
            }
            assert!(
                !x.widget_name().starts_with("agent-"),
                "{tag}: {}",
                x.widget_name()
            );
            if let Some(l) = x.downcast_ref::<gtk::Label>() {
                let t = l.label().to_string();
                let ai_word = t.split(|c: char| !c.is_alphanumeric()).any(|w| w == "AI");
                // The starter apps' AI group lists apps, not Gimbal's helpers.
                if t == "AI"
                    || t.contains("AI agent")
                    || t.contains("AI models")
                    || t.contains("AI coding")
                {
                    continue;
                }
                assert!(
                    !t.to_lowercase().contains("assistant") && !ai_word,
                    "{tag}: \"{t}\" shown with AI off"
                );
            }
        }
    }
}

#[gtk::test]
fn sunshine_is_turned_on_in_sharing_and_started() {
    let (ui, _, dir) = window_with_apps_then("welcome-sunshine", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "sunshine").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    spin();
    // M34 SI2: the sign-in is asked for before anything installs.
    let d = w.sign_in_dialog.borrow().clone().expect("asked first");
    assert!(!w.installing.get());
    assert_eq!(d.dialog.title(), "Create a remote desktop sign-in");
    rd_type(&d, "kyle-remote", "Horse-Staple-91", "Horse-Staple-91");
    settle("the setting", || !w.installing.get());
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap();
    assert!(
        calls.contains("sunshine start\nsunshine sign-in kyle-remote"),
        "{calls}"
    );
    assert!(!calls.contains("Horse-Staple-91"));
    assert!(
        !calls.contains("install-many"),
        "no rebuild for a setting alone"
    );
    assert_eq!(w.done_line.label(), "1 app installed.");
    crate::welcome::refresh_apps(&w);
    assert!(!wl_check(&w, "sunshine").is_sensitive(), "on now");
}

/// M34 SI1/SI7: the sign-in dialog's words, its checks, and Cancel leaving
/// remote desktop off.
#[gtk::test]
fn remote_desktop_asks_for_its_own_sign_in() {
    let (ui, dir) = sh_window("rd-ask");
    let p = ui.sharing.clone();
    // No admin password: no dialog, remote desktop stays off.
    std::fs::write(dir.join("polkit-refuses"), "").unwrap();
    p.desktop.set_active(true);
    spin();
    assert!(ui.sharing.sign_in_dialog.borrow().is_none());
    assert!(!p.desktop.is_active());
    assert_eq!(
        p.status.label(),
        "Nothing was changed: the admin password wasn't given."
    );
    std::fs::remove_file(dir.join("polkit-refuses")).unwrap();
    p.desktop.set_active(true);
    spin();
    let d = rd_dialog(&ui);
    assert_eq!(d.dialog.title(), "Create a remote desktop sign-in");
    assert_eq!(
        d.intro.label(),
        "This is a new user name and password only for remote desktop. It is not the password you use to log in to this computer."
    );
    assert!(
        d.warning
            .label()
            .contains("can see and control this computer")
    );
    assert_eq!(d.user.title(), "Remote desktop user name");
    assert_eq!(d.password.title(), "Remote desktop password");
    assert_eq!(d.again.title(), "Type the remote desktop password again");
    assert_eq!(d.user.text(), "", "never the login name");
    assert!(!d.remember.is_active(), "off by default");
    assert!(sh_calls(&dir).starts_with("admin password"), "asked first");
    assert_eq!(d.ok.label().unwrap_or_default(), "Create sign-in");
    for (u, pw, again, words) in [
        (
            "",
            "Horse-Staple-91",
            "Horse-Staple-91",
            "Type a remote desktop user name.",
        ),
        (
            "a:b",
            "Horse-Staple-91",
            "Horse-Staple-91",
            "The remote desktop user name can't have a colon (:).",
        ),
        (
            "alice",
            "Horse-Staple-91",
            "Horse-Staple-92",
            "The two remote desktop passwords aren't the same.",
        ),
        (
            "alice",
            "short",
            "short",
            "Too short: use at least 8 characters.",
        ),
    ] {
        rd_type(&d, u, pw, again);
        assert_eq!(d.error.label(), words);
        assert!(ui.sharing.sign_in_dialog.borrow().is_some(), "still open");
    }
    assert!(!sh_calls(&dir).contains("sunshine"), "nothing done");
    // Cancel: remote desktop stays off, nothing started or changed.
    d.dialog.close();
    spin();
    assert!(!p.desktop.is_active());
    assert!(
        !dir.join("sharing.json").exists()
            || !std::fs::read_to_string(dir.join("sharing.json"))
                .unwrap()
                .contains("remote-desktop")
    );
    assert!(!sh_calls(&dir).contains("sunshine start"));
    // Again, ticking Remember: the keyring keeps it (never in the calls).
    p.desktop.set_active(true);
    spin();
    let d = rd_dialog(&ui);
    d.remember.set_active(true);
    rd_type(&d, "kyle-remote", "Horse-Staple-91", "Horse-Staple-91");
    assert!(finish(&ui).ok);
    settle("the sign-in", || sh_calls(&dir).contains("keyring store"));
    let calls = sh_calls(&dir);
    assert!(
        calls.contains("sunshine start\nsunshine sign-in kyle-remote\nkeyring store kyle-remote"),
        "{calls}"
    );
    assert!(!calls.contains("Horse-Staple-91"));
    assert_eq!(p.sign_in_row.subtitle().unwrap_or_default(), "kyle-remote");
}

/// M34 SI5: paired devices wait for the password; a wrong one is said, a
/// right one remembered when asked; a remembered one is used without
/// asking and forgotten when it's wrong; a refusing keyring keeps nothing.
#[gtk::test]
fn remote_desktop_password_is_asked_for_and_can_be_remembered() {
    let (ui, dir) = rd_window("rd-pair");
    let p = ui.sharing.clone();
    assert!(p.unlock_row.is_visible());
    assert!(p.paired.borrow().is_empty(), "not without the password");
    assert!(
        ui.sharing.sign_in_dialog.borrow().is_none(),
        "never asked on its own"
    );
    p.unlock.emit_clicked();
    spin();
    let d = rd_dialog(&ui);
    assert_eq!(d.dialog.title(), "Remote desktop password");
    assert!(d.intro.label().contains("not your login password"));
    assert!(!d.user.is_visible() && !d.again.is_visible());
    d.password.set_text("nope-nope-nope");
    d.ok.emit_clicked();
    spin();
    assert_eq!(d.error.label(), "That isn't the remote desktop password.");
    d.password.set_text("Horse-Staple-91");
    d.remember.set_active(true);
    d.ok.emit_clicked();
    spin();
    assert!(ui.sharing.sign_in_dialog.borrow().is_none());
    assert_eq!(paired_titles(&p), vec!["Desktop"]);
    assert!(!p.unlock_row.is_visible());
    assert!(sh_calls(&dir).contains("keyring store alice"));
    // The window closes: memory goes; the keyring's copy is used.
    crate::sharing_page::forget_sign_in(&p);
    crate::sharing_page::refresh(&p);
    spin();
    assert_eq!(paired_titles(&p), vec!["Desktop"]);
    assert!(ui.sharing.sign_in_dialog.borrow().is_none(), "not asked");
    // Sunshine's password changed elsewhere: the remembered one is
    // forgotten, Sunshine isn't touched.
    rd_state(&dir, "alice", "Changed-Elsewhere-5");
    crate::sharing_page::forget_sign_in(&p);
    crate::sharing_page::refresh(&p);
    spin();
    assert_eq!(p.status.label(), "That isn't the remote desktop password.");
    assert!(sh_calls(&dir).contains("keyring clear alice"));
    assert!(p.unlock_row.is_visible());
    assert!(
        !sh_calls(&dir).contains("sunshine sign-in"),
        "never rewritten"
    );
    // A keyring that refuses keeps nothing and says so.
    std::fs::write(dir.join("keyring-refuses"), "").unwrap();
    p.pair.emit_by_name::<()>("activated", &[]);
    spin();
    let d = rd_dialog(&ui);
    d.password.set_text("Changed-Elsewhere-5");
    d.remember.set_active(true);
    d.ok.emit_clicked();
    spin();
    assert_eq!(
        p.status.label(),
        "The keyring didn't keep it; you'll be asked next time."
    );
    assert!(
        !std::fs::read_to_string(dir.join("keyring.json"))
            .unwrap()
            .contains("Changed-Elsewhere-5")
    );
    assert!(p.dialog.borrow().is_some(), "the pair dialog opens");
    assert!(!p.unlock_row.is_visible(), "known now");
    // Its 2-second poll stops with it.
    let open = p.dialog.borrow().clone().unwrap();
    open.dialog.close();
    spin();
    assert!(p.dialog.borrow().is_none());
}

/// M34 SI4: one Change…, after the admin password, never asking for the
/// current remote desktop password. Unknown current password: Sunshine's
/// sign-in is cleared and Sunshine restarts, which the dialog says. Known:
/// changed in place. Known but out of date: cleared and made anew.
#[gtk::test]
fn remote_desktop_sign_in_is_changed_after_the_admin_password() {
    let (ui, dir) = rd_window("rd-change");
    let p = ui.sharing.clone();
    let cleared = |dir: &std::path::Path| sh_calls(dir).matches("sunshine sign-in cleared").count();
    assert_eq!(p.sign_in_row.subtitle().unwrap_or_default(), "alice");
    assert_eq!(p.sign_in_button.label().unwrap_or_default(), "Change…");
    // No admin password: nothing opens, nothing changes.
    std::fs::write(dir.join("polkit-refuses"), "").unwrap();
    p.sign_in_button.emit_clicked();
    spin();
    assert!(ui.sharing.sign_in_dialog.borrow().is_none());
    assert_eq!(
        p.status.label(),
        "Nothing was changed: the admin password wasn't given."
    );
    assert!(!sh_calls(&dir).contains("sunshine sign-in"));
    std::fs::remove_file(dir.join("polkit-refuses")).unwrap();
    // The current password isn't known: the dialog says Sunshine restarts.
    p.sign_in_button.emit_clicked();
    spin();
    assert!(sh_calls(&dir).contains("admin password"));
    let d = rd_dialog(&ui);
    assert_eq!(d.dialog.title(), "Change the remote desktop sign-in");
    assert!(
        d.intro
            .label()
            .contains("not the password you use to log in")
    );
    assert!(d.intro.label().contains("Paired devices stay paired."));
    assert!(
        d.intro
            .label()
            .contains("a device streaming now is disconnected")
    );
    assert_eq!(d.ok.label().unwrap_or_default(), "Change sign-in");
    rd_type(&d, "bob", "Stone-River-88", "Stone-River-88");
    assert!(ui.sharing.sign_in_dialog.borrow().is_none());
    assert!(
        sh_calls(&dir).contains("sunshine sign-in cleared\nsunshine sign-in bob"),
        "{}",
        sh_calls(&dir)
    );
    assert_eq!(p.sign_in_row.subtitle().unwrap_or_default(), "bob");
    // Known now: changed in place, no restart, and the dialog doesn't say one.
    p.sign_in_button.emit_clicked();
    spin();
    let d = rd_dialog(&ui);
    assert!(!d.intro.label().contains("disconnected"));
    rd_type(&d, "carol", "Maple-Cloud-47", "Maple-Cloud-47");
    assert!(sh_calls(&dir).ends_with("sunshine sign-in carol\n"));
    assert_eq!(cleared(&dir), 1, "no restart");
    // Changed elsewhere since: the held password is out of date, so the
    // sign-in is cleared and made anew (the admin password was given).
    rd_state(&dir, "carol", "Changed-Elsewhere-5");
    p.sign_in_button.emit_clicked();
    spin();
    let d = rd_dialog(&ui);
    rd_type(&d, "dana", "Quiet-Harbor-62", "Quiet-Harbor-62");
    assert!(ui.sharing.sign_in_dialog.borrow().is_none());
    assert_eq!(cleared(&dir), 2);
    assert_eq!(p.sign_in_row.subtitle().unwrap_or_default(), "dana");
    assert_eq!(paired_titles(&p), vec!["Desktop"], "still paired");
    let calls = sh_calls(&dir);
    for pw in [
        "Stone-River-88",
        "Maple-Cloud-47",
        "Quiet-Harbor-62",
        "Horse-Staple-91",
    ] {
        assert!(!calls.contains(pw), "{pw}");
    }
}

/// M34 SI3/SI6: the old plain-text file is gone at start; a sign-in Gimbal
/// Manager made is flagged, and Choose… replaces it with the person's own.
#[gtk::test]
fn a_sign_in_gimbal_manager_made_is_flagged_and_replaced() {
    let (ui, _, dir) = window_with_apps_then("rd-made", "no-device\n", |dir| {
        std::fs::write(
            dir.join("sharing-state.json"),
            "{\"ssh\":false,\"folders\":false,\"remote-desktop\":true}",
        )
        .unwrap();
        rd_state(dir, "gimbal", "Made-By-Manager-0123456789");
        std::fs::write(
            dir.join("sunshine-password"),
            "Made-By-Manager-0123456789\n",
        )
        .unwrap();
    });
    assert!(!dir.join("sunshine-password").exists(), "deleted at start");
    window::show_sharing(&ui);
    let p = ui.sharing.clone();
    crate::sharing_page::refresh(&p);
    spin();
    assert!(p.made_row.is_visible());
    assert_eq!(
        p.made_row.title(),
        "Gimbal Manager chose this sign-in for you"
    );
    p.choose.emit_clicked();
    spin();
    let d = rd_dialog(&ui);
    // The password Manager made is known: changed in place, no restart.
    assert!(!d.intro.label().contains("disconnected"));
    rd_type(&d, "kyle-remote", "Horse-Staple-91", "Horse-Staple-91");
    let calls = sh_calls(&dir);
    assert!(
        calls.contains("admin password\nsunshine sign-in kyle-remote\nold sign-in removed"),
        "{calls}"
    );
    assert!(!calls.contains("cleared"), "no restart");
    assert!(!p.made_row.is_visible());
    assert_eq!(p.sign_in_row.subtitle().unwrap_or_default(), "kyle-remote");
}

/// M34 SI2: Cancel in the welcome leaves Sunshine out and installs the
/// rest.
#[gtk::test]
fn the_welcome_leaves_sunshine_out_when_its_sign_in_is_cancelled() {
    let (ui, _, dir) = window_with_apps_then("welcome-sunshine-cancel", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "sunshine").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    spin();
    let d = w.sign_in_dialog.borrow().clone().expect("asked first");
    d.dialog.close();
    spin();
    assert!(!wl_check(&w, "sunshine").is_active());
    assert!(!w.installing.get());
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap_or_default();
    assert!(!calls.contains("sunshine"), "{calls}");
}

#[gtk::test]
fn apps_already_installed_show_ticked_without_a_crash() {
    let (ui, _, _) = window_with_apps_then("welcome-installed", "no-device\n", |dir| {
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"keepassxc","name":"KeePassXC","version":"2.8.0"}],"recipes":[{"id":"lact","name":"LACT","users":["kyle"]}]}"#,
        )
        .unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    for id in ["keepassxc", "lact"] {
        let c = wl_check(&w, id);
        assert!(c.is_active() && !c.is_sensitive(), "{id}");
    }
    assert_eq!(
        w.install.label().as_deref(),
        Some("Skip"),
        "installed ones don't count"
    );
}

/// M30 AB4: an app the apt bridge installed says who updates it.
#[gtk::test]
fn the_library_says_who_updates_a_bridged_app() {
    let (ui, _, _) = window_with_apps_then("bridged-row", "no-device\n", |dir| {
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"debs":[{"id":"photocraft","version":"0.24.3-1","maintainer":"ArtCraft <a@b.c>","summary":"PhotoCraft","file":"f","sha256":"","size":1,"updatedBy":"artcraft-launcher"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("nixpkgs-apps.json"),
            r#"{"version":1,"aptBridge":{"artcraft-launcher":{"name":"ArtCraft Launcher"}}}"#,
        )
        .unwrap();
    });
    ui.tabs.set_visible_child_name("library");
    crate::apps_page::refresh(&ui.apps);
    settle("the list", || {
        rows(&ui.apps.list)
            .iter()
            .any(|r| r.title() == "PhotoCraft")
    });
    let row = rows(&ui.apps.list)
        .into_iter()
        .find(|r| r.title() == "PhotoCraft")
        .unwrap();
    assert!(
        row.subtitle()
            .unwrap_or_default()
            .contains("Updated by ArtCraft Launcher"),
        "{:?}",
        row.subtitle()
    );
}

// ---------------------------------------------------------------------------
// 0.39.2: Kyle's laptop, Dec 9
// ---------------------------------------------------------------------------

#[gtk::test]
fn the_library_shows_the_welcomes_installs_while_they_run() {
    let (ui, _, dir) = window_with_apps_then("welcome-library", "no-device\n", |dir| {
        std::fs::write(dir.join("welcome-fail-zoom"), "").unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "zoom").set_active(true);
    wl_check(&w, "vlc").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    // Both are listed as soon as they're queued.
    assert!(ui.apps.installing_group.is_visible());
    let names: Vec<String> = ui
        .apps
        .installing
        .borrow()
        .iter()
        .map(|(_, name, _)| name.clone())
        .collect();
    assert!(
        names.contains(&"Zoom".to_string()) && names.contains(&"VLC".to_string()),
        "{names:?}"
    );
    settle("the installs", || !w.installing.get());
    // VLC went in and left; Zoom's failure stays with its reason.
    let left = ui.apps.installing.borrow().clone();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].1, "Zoom");
    assert!(left[0].2.starts_with("Didn't install"), "{left:?}");
    let _ = dir;
}

#[gtk::test]
fn the_store_finds_hermes_and_has_a_way_back_to_the_welcomes_apps() {
    let (ui, _, _dir) = window_with_apps_then("store-starter", "no-device\n", |dir| {
        search_fixture(dir);
    });
    assert!(ui.apps.starter_group.is_visible(), "the Starter apps entry");
    settle("the search index", || {
        ui.apps.search.index.borrow().is_some()
    });
    ui.apps.search.entry.set_text("hermes");
    settle("the results", || {
        result_rows(&ui)
            .iter()
            .any(|(title, _)| title == "Hermes Agent")
    });
    assert!(!ui.apps.search.status.is_visible(), "no \"No apps found\"");
    assert!(
        !ui.apps.starter_group.is_visible(),
        "hidden while searching"
    );
}

#[gtk::test]
fn the_welcomes_install_command_names_its_app_in_the_sandbox_offer() {
    let (ui, _, dir) = window_with_apps("cmd-named", "no-device\n");
    std::fs::write(dir.join("nixpkgs-apps.json"), COMMAND_INDEX).unwrap();
    crate::apps_page::check_command_named(
        &ui.apps,
        "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash",
        "Hermes Agent",
    );
    let unknown = ui.apps.unknown.borrow().clone().expect("the sandbox offer");
    assert_eq!(
        unknown.heading().unwrap(),
        "Install Hermes Agent? Its installer runs in a sandbox first"
    );
    unknown.emit_by_name::<()>("response", &[&"cancel"]);
    // The Store's own command box doesn't carry the name over.
    crate::apps_page::check_command(&ui.apps, "curl -sSL https://get.example.com | sh");
    let unknown = ui.apps.unknown.borrow().clone().expect("the sandbox offer");
    assert_eq!(
        unknown.heading().unwrap(),
        "Try this installer in a sandbox?"
    );
}

// Settings search (Kyle, Dec 9).

/// The results' titles, as shown.
fn result_titles(ui: &Ui) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(row) = ui.results.row_at_index(i) {
        let mut widgets = Vec::new();
        all_widgets(row.upcast_ref(), &mut widgets);
        if let Some(label) = widgets.iter().find_map(|w| w.downcast_ref::<gtk::Label>()) {
            out.push(label.label().to_string());
        }
        i += 1;
    }
    out
}

/// Types `text` into the search and searches now, without its delay (a
/// busy test run can take longer than any wait), then lets it draw.
fn search_for(ui: &Ui, text: &str) {
    ui.search.set_text(text);
    ui.search.emit_by_name::<()>("search-changed", &[]);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(100) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gtk::test]
fn the_sidebar_is_the_search_index_pages_in_order() {
    let (ui, _) = window("search-pages", "no-device\n");
    let pages = gm_core::settings_search::PAGES;
    assert_eq!(ui.settings_pages.len(), pages.len());
    for (i, ((row, page), want)) in ui.settings_pages.iter().zip(pages).enumerate() {
        assert_eq!(page.tag().as_deref(), Some(want.tag));
        assert_eq!(page.title(), want.title);
        assert_eq!(
            ui.pages.row_at_index(i32::try_from(i).unwrap()).as_ref(),
            Some(row)
        );
        let mut widgets = Vec::new();
        all_widgets(row.upcast_ref(), &mut widgets);
        assert!(
            widgets
                .iter()
                .filter_map(|w| w.downcast_ref::<gtk::Label>())
                .any(|l| l.label() == want.title),
            "the sidebar row for {} says something else",
            want.tag
        );
    }
}

#[gtk::test]
fn every_searchable_setting_is_on_its_page() {
    let (ui, _, _) = window_with_apps("search-settings", "no-device\n");
    for setting in gm_core::settings_search::SETTINGS {
        let (row, page) = ui
            .settings_pages
            .iter()
            .find(|(_, p)| p.tag().as_deref() == Some(setting.page))
            .unwrap();
        ui.pages.select_row(Some(row));
        for _ in 0..50 {
            glib::MainContext::default().iteration(false);
        }
        assert!(
            window::find_setting(page, setting).is_some(),
            "{} isn't on {} (group \"{}\", row \"{}\")",
            setting.title(),
            setting.page,
            setting.group,
            setting.row
        );
    }
}

#[gtk::test]
fn searching_opens_the_page_at_the_setting() {
    let (ui, _) = window("search-open", "no-device\n");
    assert!(ui.pages.is_mapped());
    search_for(&ui, "text size");
    assert!(
        !ui.pages.is_mapped(),
        "the results take the sidebar's place"
    );
    assert_eq!(
        result_titles(&ui).first().map(String::as_str),
        Some("Text size")
    );

    // Enter opens the first result.
    ui.search.emit_activate();
    assert_eq!(
        ui.pages.selected_row().as_ref(),
        Some(&ui.accessibility_row)
    );
    let (_, page) = ui
        .settings_pages
        .iter()
        .find(|(r, _)| *r == ui.accessibility_row)
        .unwrap();
    let setting = gm_core::settings_search::SETTINGS
        .iter()
        .find(|s| s.row == "Text size")
        .unwrap();
    let found = window::find_setting(page, setting).unwrap();
    assert!(found.has_css_class("search-found"), "the setting is marked");

    // A result picked from the list.
    search_for(&ui, "wallpaper");
    ui.results.row_at_index(0).unwrap().emit_activate();
    assert_eq!(ui.pages.selected_row().as_ref(), Some(&ui.appearance_row));

    // A setting far down its page is scrolled to the top, and stays there
    // after the second try (no scrolling past it).
    ui.window.set_default_size(900, 600);
    search_for(&ui, "corner roundness");
    ui.search.emit_activate();
    let (_, page) = ui
        .settings_pages
        .iter()
        .find(|(r, _)| *r == ui.appearance_row)
        .unwrap();
    let setting = gm_core::settings_search::SETTINGS
        .iter()
        .find(|s| s.row == "Corner roundness")
        .unwrap();
    let row = window::find_setting(page, setting).unwrap();
    let scrolled = row
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
        .unwrap();
    let top = || {
        row.compute_point(&scrolled, &gtk::graphene::Point::new(0.0, 0.0))
            .map_or(f32::MAX, |p| p.y())
    };
    // Laid out (a row that isn't is at 0) and at the top.
    settle("the row to reach the top", || {
        scrolled.vadjustment().upper() > 0.0 && (0.0..=40.0).contains(&top())
    });
    search_for(&ui, "corner roundness");
    // The results list takes the sidebar's place and the page may be laid
    // out again; the scroll back to the row can come on a later pass (slow
    // under load). Wait for it, then make sure it stays there: an earlier
    // search's scroll (Wallpaper, above) must not pull the page back.
    settle("the row to be back at the top", || {
        (0.0..=40.0).contains(&top())
    });
    let held = Instant::now();
    while held.elapsed() < Duration::from_millis(300) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(5));
        assert!((0.0..=40.0).contains(&top()), "scrolled past it: {}", top());
    }

    // Clearing the search brings the sidebar back.
    search_for(&ui, "");
    assert!(ui.pages.is_mapped());
}

#[gtk::test]
fn a_search_with_nothing_found_says_so() {
    let (ui, _) = window("search-nothing", "no-device\n");
    search_for(&ui, "xylophone");
    assert!(result_titles(&ui).is_empty());
    let mut widgets = Vec::new();
    all_widgets(ui.results.upcast_ref(), &mut widgets);
    assert!(
        widgets
            .iter()
            .filter_map(|w| w.downcast_ref::<gtk::Label>())
            .any(|l| l.label() == "No settings match" && l.is_mapped())
    );
}

/// The stand-in computer has no battery: Power's battery rows are hidden,
/// so the search doesn't offer them.
#[gtk::test]
fn settings_this_computer_doesnt_show_arent_offered() {
    let (ui, _, _) = window_with_apps("search-hidden", "no-device\n");
    // Power reads the computer when it's first shown.
    ui.pages.select_row(Some(&ui.power_row));
    settle("Power's read", || !ui.power.battery_group.is_visible());
    search_for(&ui, "preserve battery health");
    assert!(
        !result_titles(&ui).contains(&"Preserve battery health".to_owned()),
        "{:?}",
        result_titles(&ui)
    );
    search_for(&ui, "light or dark");
    assert_eq!(
        result_titles(&ui).first().map(String::as_str),
        Some("Light or dark")
    );
}

#[gtk::test]
fn searching_for_keyboard_shortcuts_opens_them() {
    let (ui, _, _) = window_with_apps("search-shortcuts", "no-device\n");
    search_for(&ui, "keyboard shortcuts");
    assert_eq!(
        result_titles(&ui).first().map(String::as_str),
        Some("Keyboard shortcuts")
    );
    ui.search.emit_activate();
    assert_eq!(ui.pages.selected_row().as_ref(), Some(&ui.keyboard_row));
    settle("the shortcuts page", || {
        ui.keyboard
            .nav
            .visible_page()
            .and_then(|p| p.tag())
            .as_deref()
            == Some("shortcuts")
    });
}

/// D16: with AI off, searching for the assistant finds only the page
/// that turns it on.
#[gtk::test]
fn with_ai_off_the_search_shows_nothing_agentic() {
    let (ui, _, _) = window_with_apps("search-vanilla", "no-device\n");
    search_for(&ui, "assistant");
    assert_eq!(result_titles(&ui), ["AI & Agents"]);
    assert_vanilla(&ui, "the settings search");
}

// ------------------------------------------------------------ M33 close button

fn in_toplevels(window: &adw::ApplicationWindow) -> bool {
    let list = gtk::Window::toplevels();
    (0..list.n_items()).any(|i| list.item(i).as_ref() == Some(window.upcast_ref()))
}

/// M33 CL1: the window's ✕ hides the window, so shown again it is still
/// the app's window and its ✕ still works. Destroyed (0.40.4), it came
/// back without its application and GTK ignored the second close.
#[gtk::test]
fn closing_the_window_works_every_time_it_is_opened() {
    let (ui, _, _) = window_with_apps("close-twice", "no-device\n");
    let app = ui.app.clone();
    for round in 1..=3 {
        assert!(ui.window.is_visible(), "round {round}: not shown");
        ui.window.close();
        spin();
        assert!(
            !ui.window.is_visible(),
            "round {round}: the ✕ left the window open"
        );
        assert_eq!(
            ui.window.application().as_ref(),
            Some(app.upcast_ref::<gtk::Application>()),
            "round {round}: the window lost its application"
        );
        assert!(
            in_toplevels(&ui.window),
            "round {round}: GTK dropped the window"
        );
        ui.window.present();
        spin();
    }
}

/// M33 CL2: the app counts as idle only with nothing on screen and nothing
/// counted as staying (the welcome stepped aside, its installs).
#[gtk::test]
fn the_app_is_idle_only_when_nothing_is_shown_or_staying() {
    let (ui, _, _) = window_with_apps("quit-idle", "no-device\n");
    assert!(!crate::window::idle(&ui), "the window is shown");
    let w = welcome_for(&ui);
    ui.window.close();
    spin();
    assert!(!crate::window::idle(&ui), "the welcome is shown");
    crate::welcome::stay(&ui);
    w.window.set_visible(false);
    spin();
    assert!(
        !crate::window::idle(&ui),
        "the welcome stepped aside and will come back"
    );
    crate::welcome::stay(&ui);
    crate::welcome::leave(&ui);
    assert!(!crate::window::idle(&ui), "one stay is still counted");
    crate::welcome::leave(&ui);
    assert!(crate::window::idle(&ui), "nothing left");
    // The stand-in app is never quit for real.
    crate::window::quit_when_idle(&ui);
    ui.window.present();
    spin();
    assert!(ui.window.is_visible());
}

/// M33 CL3: the first launch's flags open its first window only. A later
/// plain launch shows Gimbal Manager's window, not the login's welcome
/// again; one with a flag opens what it names.
#[gtk::test]
fn a_later_launch_opens_what_it_asks_for() {
    let launch = crate::Launch::new(vec!["--welcome-at-login".into()]);
    assert_eq!(launch.args(), ["--welcome-at-login"]);
    assert!(
        launch.args().is_empty(),
        "the flags came back a second time"
    );

    let (ui, _, _) = window_with_apps("later-launch", "no-device\n");
    let app = ui.app.clone();
    ui.window.close();
    spin();
    crate::activate(&app, &ui, &launch.args());
    spin();
    assert!(
        ui.window.is_visible(),
        "a plain launch didn't show the window"
    );
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("settings"));

    crate::activate(&app, &ui, &["--library".to_string()]);
    spin();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("library"));
    crate::activate(&app, &ui, &["--keyboard".to_string()]);
    spin();
    assert_eq!(ui.pages.selected_row().as_ref(), Some(&ui.keyboard_row));
}

// ------------------------------------------------------------ HANDOFF-16 R

#[gtk::test]
fn ticking_rstudio_ticks_r_and_keeps_it_ticked() {
    let (ui, _, _) = window_with_apps_then("welcome-rstudio", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    let r = wl_check(&w, "r");
    let rstudio = wl_check(&w, "rstudio");
    assert!(!r.is_active() && r.is_sensitive());
    rstudio.set_active(true);
    assert!(r.is_active(), "RStudio brings R");
    assert!(!r.is_sensitive(), "R can't be unticked while RStudio is");
    let row = w
        .rows
        .borrow()
        .iter()
        .find(|x| x.app.id == "r")
        .map(|x| x.row.clone())
        .unwrap();
    assert!(row.subtitle().unwrap().ends_with("RStudio needs it"));
    assert_eq!(w.install.label().as_deref(), Some("Install 2 apps"));
    rstudio.set_active(false);
    assert!(r.is_active() && r.is_sensitive(), "R stays, and can go now");
    assert!(!row.subtitle().unwrap().contains("needs it"));
    r.set_active(false);
    assert_eq!(w.install.label().as_deref(), Some("Skip"));
}

#[gtk::test]
fn r_asks_for_its_projects_folder_then_installs_with_rstudio_and_sets_up() {
    let (ui, _, dir) = window_with_apps_then("welcome-r", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "rstudio").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    let q = w.r_question.borrow().clone().expect("the folder question");
    assert_eq!(
        q.dialog.heading().unwrap(),
        "Where will your R projects be?"
    );
    assert_eq!(q.entry.text(), "~/R-projects");
    assert!(!w.installing.get(), "nothing starts before the answer");
    // R's own package library is refused.
    q.entry.set_text("~/R");
    assert!(q.error.is_visible() && !q.dialog.is_response_enabled("use"));
    assert!(q.error.label().starts_with("~/R is where R keeps"));
    q.entry.set_text("~/Research/R work");
    assert!(!q.error.is_visible() && q.dialog.is_response_enabled("use"));
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the installs", || {
        !w.installing.get() && !w.states.borrow().is_empty()
    });
    settle("the installs end", || !w.installing.get());
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap();
    // One rebuild: R's recipe and RStudio's .deb together, R first.
    assert!(
        calls.contains("install-many recipe:r:latest files 1"),
        "{calls}"
    );
    let order: Vec<&str> = w.states.borrow().iter().map(|(id, _, _)| *id).collect();
    assert_eq!(order, ["r", "rstudio"]);
    let setup = std::fs::read_to_string(dir.join("r-setup")).unwrap();
    let want = glib::home_dir().join("Research/R work");
    assert_eq!(setup.trim(), format!("setup --projects {}", want.display()));
    assert_eq!(w.done_line.label(), "2 apps installed.");
    let apps = gm_system::installed(&dir).unwrap();
    assert!(apps.recipe("r").is_some() && apps.deb("rstudio").is_some());
}

#[gtk::test]
fn leaving_r_out_leaves_rstudio_out_and_installs_the_rest() {
    let (ui, _, dir) = window_with_apps_then("welcome-r-out", "no-device\n", |_| {});
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "rstudio").set_active(true);
    wl_check(&w, "firefox").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    let q = w.r_question.borrow().clone().expect("the folder question");
    q.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(!wl_check(&w, "r").is_active() && !wl_check(&w, "rstudio").is_active());
    settle("the installs", || !w.states.borrow().is_empty());
    settle("the installs end", || !w.installing.get());
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap();
    assert!(
        calls.contains("install-many nix:firefox:latest files 0"),
        "{calls}"
    );
    assert!(!dir.join("r-setup").exists());
    assert_eq!(w.done_line.label(), "1 app installed.");
}

#[gtk::test]
fn rs_setup_failing_says_so_but_r_counts_as_installed() {
    let (ui, _, dir) = window_with_apps_then("welcome-r-setup-fails", "no-device\n", |dir| {
        std::fs::write(dir.join("r-setup-fails"), "").unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "r").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    let q = w.r_question.borrow().clone().expect("the folder question");
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the installs", || !w.states.borrow().is_empty());
    settle("the installs end", || !w.installing.get());
    let state = w
        .states
        .borrow()
        .iter()
        .find(|(id, _, _)| *id == "r")
        .map(|(_, _, l)| l.label().to_string())
        .unwrap();
    assert!(
        state.starts_with("Installed, but its setup stopped: "),
        "{state}"
    );
    assert!(state.contains("gimbal-r setup"), "{state}");
    assert_eq!(w.done_line.label(), "1 app installed.");
    let _ = dir;
}

#[gtk::test]
fn rstudio_alone_when_r_is_set_up_already() {
    let (ui, _, dir) = window_with_apps_then("welcome-rstudio-only", "no-device\n", |dir| {
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"recipes":[{"id":"r","name":"R","users":["kyle"]}]}"#,
        )
        .unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    crate::welcome::refresh_apps(&w);
    let r = wl_check(&w, "r");
    assert!(r.is_active() && !r.is_sensitive(), "R is installed");
    wl_check(&w, "rstudio").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    assert!(w.r_question.borrow().is_none(), "no folder question");
    settle("the installs", || !w.states.borrow().is_empty());
    settle("the installs end", || !w.installing.get());
    let order: Vec<&str> = w.states.borrow().iter().map(|(id, _, _)| *id).collect();
    assert_eq!(order, ["rstudio"]);
    assert!(!dir.join("r-setup").exists());
}

#[gtk::test]
fn the_store_s_r_recipe_asks_for_the_folder_after_it_installs() {
    let (ui, _, dir) = window_with_apps("store-r", "no-device\n");
    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Recipe {
            id: "r".into(),
            name: "R".into(),
            instead_of: String::new(),
            channel: gm_core::apps::Channel::Stable,
        },
    );
    assert!(finish(&ui).ok);
    settle("the folder question", || {
        ui.apps.r_question.borrow().is_some()
    });
    let q = ui.apps.r_question.borrow().clone().unwrap();
    assert_eq!(
        q.dialog.heading().unwrap(),
        "R is installed. Where will your R projects be?"
    );
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("R's setup", || {
        ui.apps.last_toast.borrow().starts_with("R is set up")
    });
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "R is set up. Your R projects are in ~/R-projects."
    );
    let setup = std::fs::read_to_string(dir.join("r-setup")).unwrap();
    assert!(setup.trim().ends_with("/R-projects"), "{setup}");
    // Not now: nothing set up, and it says how to later.
    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Recipe {
            id: "r".into(),
            name: "R".into(),
            instead_of: String::new(),
            channel: gm_core::apps::Channel::Stable,
        },
    );
    assert!(finish(&ui).ok);
    settle("the folder question", || {
        ui.apps.r_question.borrow().is_some()
    });
    let q = ui.apps.r_question.borrow().clone().unwrap();
    q.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(ui.apps.last_toast.borrow().contains("gimbal-r setup"));
    assert_eq!(
        std::fs::read_to_string(dir.join("r-setup"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

// ------------------------------------------------------- HANDOFF-17 Maya

/// Drives for Maya's question: the system drive (an NVMe holding / and the
/// home folder), a roomier NVMe, a SATA SSD, a hard disk and a small SSD.
const MAYA_LSBLK: &str = r#"{"blockdevices": [
  {"name": "nvme0n1", "tran": "nvme", "model": "System NVMe", "children": [
    {"name": "nvme0n1p1", "mountpoints": ["/boot"], "fsavail": 900000000},
    {"name": "nvme0n1p2", "mountpoints": ["/", "/nix"], "fsavail": 300000000000}]},
  {"name": "nvme1n1", "tran": "nvme", "model": "Fast NVMe", "children": [
    {"name": "nvme1n1p1", "mountpoints": ["/mnt/fast"], "fsavail": 400000000000, "label": "fast"}]},
  {"name": "sda", "tran": "sata", "model": "Big SSD", "rota": false, "children": [
    {"name": "sda1", "mountpoints": ["/mnt/ssd"], "fsavail": 900000000000, "label": "ssd"}]},
  {"name": "sdb", "tran": "sata", "model": "Spinner", "rota": true, "children": [
    {"name": "sdb1", "mountpoints": ["/mnt/hdd"], "fsavail": 2000000000000}]},
  {"name": "sdc", "tran": "sata", "model": "Small SSD", "children": [
    {"name": "sdc1", "mountpoints": ["/mnt/small"], "fsavail": 50000000000}]}
]}"#;

fn maya_call_lines(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("maya-calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn maya_row(q: &crate::maya_setup_ui::Question, folder: &str) -> gtk::CheckButton {
    q.rows
        .iter()
        .find(|(_, c)| c.folder == std::path::Path::new(folder))
        .map(|(b, _)| b.clone())
        .unwrap_or_else(|| panic!("no row for {folder}"))
}

#[gtk::test]
fn maya_asks_which_drive_then_installs_and_opens_its_setup() {
    let (ui, _, dir) = window_with_apps_then("welcome-maya", "no-device\n", |dir| {
        std::fs::write(dir.join("maya-lsblk.json"), MAYA_LSBLK).unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "maya").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    settle("the drive question", || w.maya_question.borrow().is_some());
    let q = w.maya_question.borrow().clone().unwrap();
    assert_eq!(
        q.dialog.heading().unwrap(),
        "Where should Maya keep its models?"
    );
    assert!(q.dialog.body().contains("70–260 GB"));
    assert!(!w.installing.get(), "nothing starts before the answer");
    // The roomiest NVMe that isn't the system drive is offered first.
    assert_eq!(q.entry.text(), "/mnt/fast/Models");
    assert!(maya_row(&q, "/mnt/fast/Models").is_active());
    let titles: Vec<String> = q.rows.iter().map(|(_, c)| c.title.clone()).collect();
    assert_eq!(
        titles,
        [
            "fast (Fast NVMe)",
            "System NVMe",
            "ssd (Big SSD)",
            "Small SSD",
            "Spinner"
        ]
    );
    // The hard disk and the small drive can't be chosen, and say why.
    let hdd = maya_row(&q, "/mnt/hdd/Models");
    let hdd_row = hdd
        .parent()
        .and_then(|x| x.ancestor(adw::ActionRow::static_type()));
    assert!(!hdd_row.unwrap().is_sensitive());
    q.entry.set_text("/mnt/small/AI");
    assert!(q.error.is_visible() && !q.dialog.is_response_enabled("use"));
    assert_eq!(
        q.error.label(),
        "Only 50 GB free. Maya's models need at least 100 GB."
    );
    q.entry.set_text("/mnt/hdd/AI");
    assert_eq!(
        q.error.label(),
        "A hard disk is too slow for Maya's models."
    );
    // Kyle's choice: the system drive, in the home folder.
    maya_row(&q, &format!("{}/Models", glib::home_dir().display())).set_active(true);
    assert_eq!(q.entry.text(), "~/Models");
    assert!(!q.error.is_visible() && q.dialog.is_response_enabled("use"));
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the installs", || !w.states.borrow().is_empty());
    settle("the installs end", || !w.installing.get());
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap();
    assert!(
        calls.contains("install-many recipe:maya:latest files 0"),
        "{calls}"
    );
    let want = glib::home_dir().join("Models");
    assert_eq!(
        maya_call_lines(&dir),
        [
            format!("check --models {}", want.display()),
            format!("setup --models {}", want.display())
        ]
    );
    let state = w
        .states
        .borrow()
        .iter()
        .find(|(id, _, _)| *id == "maya")
        .map(|(_, _, l)| l.label().to_string())
        .unwrap();
    assert_eq!(state, "Installed · its setup is open in a terminal window");
    assert_eq!(w.done_line.label(), "1 app installed.");
    assert!(gm_system::installed(&dir).unwrap().recipe("maya").is_some());
}

#[gtk::test]
fn leaving_maya_out_installs_the_rest() {
    let (ui, _, dir) = window_with_apps_then("welcome-maya-out", "no-device\n", |dir| {
        std::fs::write(dir.join("maya-lsblk.json"), MAYA_LSBLK).unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "maya").set_active(true);
    wl_check(&w, "firefox").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    settle("the drive question", || w.maya_question.borrow().is_some());
    let q = w.maya_question.borrow().clone().unwrap();
    q.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(!wl_check(&w, "maya").is_active());
    settle("the installs", || !w.states.borrow().is_empty());
    settle("the installs end", || !w.installing.get());
    let calls = std::fs::read_to_string(dir.join("welcome-calls")).unwrap();
    assert!(
        calls.contains("install-many nix:firefox:latest files 0"),
        "{calls}"
    );
    assert!(maya_call_lines(&dir).is_empty());
    assert_eq!(w.done_line.label(), "1 app installed.");
}

#[gtk::test]
fn a_folder_gimbal_maya_refuses_says_why_and_maya_counts_as_installed() {
    let (ui, _, dir) = window_with_apps_then("welcome-maya-refused", "no-device\n", |dir| {
        std::fs::write(dir.join("maya-lsblk.json"), MAYA_LSBLK).unwrap();
        std::fs::write(dir.join("maya-check-fails"), "").unwrap();
    });
    let w = welcome_for(&ui);
    crate::welcome::open_part(&w, "apps");
    wl_check(&w, "maya").set_active(true);
    crate::welcome::start_installs(&w, &crate::welcome::ticked(&w));
    settle("the drive question", || w.maya_question.borrow().is_some());
    let q = w.maya_question.borrow().clone().unwrap();
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the installs", || !w.states.borrow().is_empty());
    settle("the installs end", || !w.installing.get());
    let state = w
        .states
        .borrow()
        .iter()
        .find(|(id, _, _)| *id == "maya")
        .map(|(_, _, l)| l.label().to_string())
        .unwrap();
    assert!(
        state.starts_with("Installed, but its setup stopped: That drive has 50 GB free."),
        "{state}"
    );
    assert!(state.contains("gimbal-maya setup"), "{state}");
    // Only the check ran: no terminal was opened.
    assert_eq!(maya_call_lines(&dir).len(), 1);
    assert_eq!(w.done_line.label(), "1 app installed.");
}

#[gtk::test]
fn the_store_s_maya_recipe_asks_for_the_drive_after_it_installs() {
    let (ui, _, dir) = window_with_apps_then("store-maya", "no-device\n", |dir| {
        std::fs::write(dir.join("maya-lsblk.json"), MAYA_LSBLK).unwrap();
        // gimbal-maya saved a folder before: it's offered again.
        std::fs::create_dir_all(dir.join("gimbal-maya")).unwrap();
        std::fs::write(
            dir.join("gimbal-maya/settings.json"),
            r#"{"models": "/mnt/ssd/Maya-models"}"#,
        )
        .unwrap();
    });
    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Recipe {
            id: "maya".into(),
            name: "Project Maya".into(),
            instead_of: String::new(),
            channel: gm_core::apps::Channel::Stable,
        },
    );
    assert!(finish(&ui).ok);
    settle("the drive question", || {
        ui.apps.maya_question.borrow().is_some()
    });
    let q = ui.apps.maya_question.borrow().clone().unwrap();
    assert_eq!(
        q.dialog.heading().unwrap(),
        "Project Maya is installed. Where should Maya keep its models?"
    );
    assert_eq!(q.entry.text(), "/mnt/ssd/Maya-models");
    assert!(maya_row(&q, "/mnt/ssd/Maya-models").is_active());
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("Maya's setup", || {
        ui.apps
            .last_toast
            .borrow()
            .starts_with("Maya's setup is open")
    });
    assert_eq!(
        maya_call_lines(&dir),
        [
            "check --models /mnt/ssd/Maya-models",
            "setup --models /mnt/ssd/Maya-models"
        ]
    );
    // Not now: nothing set up, and it says how to later.
    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Recipe {
            id: "maya".into(),
            name: "Project Maya".into(),
            instead_of: String::new(),
            channel: gm_core::apps::Channel::Stable,
        },
    );
    assert!(finish(&ui).ok);
    settle("the drive question", || {
        ui.apps.maya_question.borrow().is_some()
    });
    let q = ui.apps.maya_question.borrow().clone().unwrap();
    q.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(ui.apps.last_toast.borrow().contains("gimbal-maya setup"));
    assert_eq!(maya_call_lines(&dir).len(), 2);
}

#[gtk::test]
fn mayas_app_page_moves_its_models_to_another_drive() {
    let (ui, _, dir) = window_with_apps_then("maya-move", "no-device\n", |dir| {
        std::fs::write(dir.join("maya-lsblk.json"), MAYA_LSBLK).unwrap();
        std::fs::write(
            dir.join("nixpkgs-apps.json"),
            r#"{"version":1,"apps":{},"recipes":{"maya":{"name":"Project Maya",
              "summary":"Runs big AI models on your own AMD graphics cards.","distro":"ubuntu"}}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"recipes":[{"id":"maya","name":"Project Maya","users":["kyle"]}]}"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("gimbal-maya")).unwrap();
        std::fs::write(
            dir.join("gimbal-maya/settings.json"),
            r#"{"models": "/mnt/ssd/Maya-models"}"#,
        )
        .unwrap();
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    ui.tabs.set_visible_child_name("library");
    crate::apps_page::refresh(&ui.apps);
    let ap = open_installed(&ui, "Project Maya");
    let button = find_widget(ap.kinds.upcast_ref(), "maya-move")
        .expect("Move models…")
        .downcast::<gtk::Button>()
        .unwrap();
    assert_eq!(button.label().as_deref(), Some("Move models…"));
    button.emit_clicked();
    settle("the drive question", || {
        ui.apps.maya_question.borrow().is_some()
    });
    let q = ui.apps.maya_question.borrow().clone().unwrap();
    assert_eq!(
        q.dialog.heading().unwrap(),
        "Move Maya's models? They're in /mnt/ssd/Maya-models now."
    );
    maya_row(&q, "/mnt/fast/Models").set_active(true);
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the move", || {
        ui.apps
            .last_toast
            .borrow()
            .starts_with("Maya's models are now")
    });
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Maya's models are now in /mnt/fast/Models."
    );
    assert_eq!(maya_call_lines(&dir), ["move --models /mnt/fast/Models"]);
}

// ---- HANDOFF-20: Project Maya's updates in the Library ----

const MAYA_NEWER: &str = r#"{"installed": "v1.2.11", "latest": "v1.2.14", "newer": true, "running": false, "error": null, "summary": "Faster starts for local AI models."}"#;
const MAYA_RUNNING: &str = r#"{"installed": "v1.2.11", "latest": "v1.2.14", "newer": true, "running": true, "error": null, "summary": null}"#;
const MAYA_UP_TO_DATE: &str = r#"{"installed": "v1.2.14", "latest": "v1.2.14", "newer": false, "running": false, "error": null, "summary": null}"#;
const MAYA_ERROR: &str = r#"{"installed": "v1.2.11", "latest": null, "newer": false, "running": false, "error": "GitHub couldn't be reached (timeout)", "summary": null}"#;

/// The Maya recipe installed, and a stand-in `gimbal-maya`: `status --json`
/// answers `maya-status.json` (or fails when `maya-status-fails` exists);
/// `update` prints its lines, fails when `maya-update-fails` exists, else
/// leaves `maya-status-after.json` as the status. Every call goes to
/// `maya-update-calls`.
fn maya_fixture(dir: &std::path::Path, status: &str, recipe: bool) {
    if recipe {
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"recipes":[{"id":"maya","name":"Project Maya","users":["kyle"]}]}"#,
        )
        .unwrap();
    }
    std::fs::write(dir.join("maya-status.json"), status).unwrap();
    std::fs::write(dir.join("maya-status-after.json"), MAYA_UP_TO_DATE).unwrap();
    let d = dir.display();
    let script = format!(
        r#"#!/bin/sh
d='{d}'
echo "$*" >> "$d/maya-update-calls"
case "$1" in
  status)
    if [ -f "$d/maya-status-fails" ]; then echo "gimbal-maya: something broke" >&2; exit 1; fi
    cat "$d/maya-status.json" ;;
  update)
    echo "Updating Maya from v1.2.11 to v1.2.14…" >&2
    if [ -f "$d/maya-update-fails" ]; then
      echo "gimbal-maya: files in Maya's folder were changed by hand, so Maya wasn't updated. Nothing was changed." >&2
      exit 1
    fi
    echo "Maya is v1.2.14. Its engine is rebuilt the next time it starts, which can take a few minutes." >&2
    cp "$d/maya-status-after.json" "$d/maya-status.json" ;;
esac
"#
    );
    let program = dir.join("gimbal-maya");
    std::fs::write(&program, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// M45: M40's default for Maya is off (pinned); tests of Maya's update set
/// its switch on first.
fn maya_on(dir: &std::path::Path) {
    std::fs::write(
        dir.join("auto-update.json"),
        r#"{"version":1,"on":["maya"],"off":[],"maya_carried":true}"#,
    )
    .unwrap();
}

fn maya_calls(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("maya-update-calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn maya_lib_row(ui: &Ui) -> Option<adw::ActionRow> {
    rows(&ui.apps.list)
        .into_iter()
        .find(|r| r.title() == "Project Maya")
}

fn check_now(ui: &Ui) {
    ui.apps.check_updates.emit_clicked();
    settle("the check", || !ui.apps.checking.get());
}

#[gtk::test]
fn the_library_lists_project_mayas_update_and_installs_it() {
    let (ui, _, dir) = window_with_apps_then("library-maya", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, true);
        maya_on(dir);
    });
    settle("Maya's check", || ui.apps.maya.borrow().is_some());
    settle("the row", || {
        find_button(ui.apps.list.upcast_ref(), "update-maya").is_some()
    });
    let row = maya_lib_row(&ui).unwrap();
    assert_eq!(row.widget_name(), "maya-update");
    assert_eq!(
        row.subtitle().unwrap(),
        "1.2.11 → 1.2.14 · Faster starts for local AI models. · The first start after the update rebuilds Maya's engine, which can take a few minutes"
    );
    assert_eq!(badge(&ui), 1);
    assert!(ui.apps.check_updates.is_visible());

    // Running: the row says when it happens.
    std::fs::write(dir.join("maya-status.json"), MAYA_RUNNING).unwrap();
    check_now(&ui);
    assert!(
        maya_lib_row(&ui)
            .unwrap()
            .subtitle()
            .unwrap()
            .ends_with("Maya updates after the answer it's writing, then starts again; rebuilding its engine can take a few minutes")
    );
    assert_eq!(ui.apps.note.label(), "An update is available.");

    // Update runs `gimbal-maya update` and shows its lines.
    std::fs::write(dir.join("maya-status.json"), MAYA_NEWER).unwrap();
    check_now(&ui);
    let before = maya_calls(&dir).len();
    find_button(ui.apps.list.upcast_ref(), "update-maya")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{outcome:?}");
    // Update, then the status asked again.
    assert_eq!(maya_calls(&dir)[before], "update");
    settle("the toast", || {
        ui.apps
            .last_toast
            .borrow()
            .starts_with("Project Maya is updated")
    });
    assert_eq!(
        *ui.apps.last_toast.borrow(),
        "Project Maya is updated to version 1.2.14. Its engine is rebuilt the next time it starts, which can take a few minutes."
    );
    // Asked again: up to date, so no update and no badge.
    settle("the new status", || {
        ui.apps.maya.borrow().as_ref().is_some_and(|s| !s.newer)
    });
    settle("the redraw", || {
        find_button(ui.apps.list.upcast_ref(), "update-maya").is_none()
    });
    assert!(
        maya_lib_row(&ui)
            .unwrap()
            .subtitle()
            .unwrap()
            .starts_with("Gimbal recipe")
    );
    assert_eq!(badge(&ui), 0);
    // The record the weekly notification counts from agrees.
    let record = gm_system::maya::read_record(&dir.join("maya-update.json"));
    assert!(!record.newer());
}

#[gtk::test]
fn a_failed_maya_update_keeps_its_reason() {
    let (ui, _, _) = window_with_apps_then("library-maya-fails", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, true);
        maya_on(dir);
        std::fs::write(dir.join("maya-update-fails"), "").unwrap();
    });
    settle("the row", || {
        find_button(ui.apps.list.upcast_ref(), "update-maya").is_some()
    });
    find_button(ui.apps.list.upcast_ref(), "update-maya")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(!outcome.ok);
    assert_eq!(
        outcome.message,
        "files in Maya's folder were changed by hand, so Maya wasn't updated. Nothing was changed."
    );
    // The reason can be copied, from the dialog and from the page behind it
    // (Kyle, Dec 24: he had to type an error out by hand). Getting the focus
    // doesn't select it.
    let form = ui.apps.progress.borrow().clone().expect("the dialog stays");
    for label in [&form.stage, &ui.apps.note] {
        assert_eq!(label.label(), outcome.message);
        assert!(label.is_selectable());
        label.grab_focus();
        assert_eq!(label.selection_bounds(), None);
        label.select_region(0, -1);
        assert_eq!(
            label.selection_bounds(),
            Some((0, outcome.message.chars().count() as i32))
        );
    }
    form.dialog.force_close();
}

#[gtk::test]
fn update_all_includes_project_maya() {
    let (ui, _, dir) = window_with_apps_then("library-maya-all", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, true);
        maya_on(dir);
    });
    let file = appimage(&dir, "org.example.Zed", "Zed Tool", "1.0", 2);
    appimage_preview(&ui, &file)
        .dialog
        .emit_by_name::<()>("response", &[&"add"]);
    assert!(finish(&ui).ok);
    std::fs::write(
        dir.join("updates.json"),
        r#"{"org.example.Zed":{"version":"2.0","url":"https://example.com/Zed-2.0-x86_64.AppImage","file_name":"Zed-2.0-x86_64.AppImage"}}"#,
    )
    .unwrap();
    check_now(&ui);
    settle("both waiting", || badge(&ui) == 2);
    assert_eq!(ui.apps.note.label(), "2 updates are available.");
    // Updates first: Maya's row is one of the two at the top.
    assert!(app_titles(&ui)[..2].contains(&"Project Maya".to_string()));
    assert!(ui.apps.update_all.is_visible());
    ui.apps.update_all.emit_clicked();
    settle("both updates", || {
        *ui.apps.last_toast.borrow() == "Your apps are updated."
    });
    assert!(maya_calls(&dir).iter().any(|c| c == "update"));
    let apps = gm_system::installed(&dir).unwrap();
    assert_eq!(apps.appimage("org.example.Zed").unwrap().version, "2.0");
}

#[gtk::test]
fn no_maya_row_when_up_to_date_failing_or_not_installed() {
    // Up to date, or the latest unknown: no update.
    for (name, status) in [
        ("maya-current", MAYA_UP_TO_DATE),
        ("maya-unknown", MAYA_ERROR),
    ] {
        let (ui, _, dir) = window_with_apps_then(name, "no-device\n", |dir| {
            maya_fixture(dir, status, true);
            maya_on(dir);
        });
        settle("Maya's check", || ui.apps.maya.borrow().is_some());
        assert!(find_button(ui.apps.list.upcast_ref(), "update-maya").is_none());
        assert_eq!(badge(&ui), 0);
        assert!(maya_calls(&dir).iter().all(|c| c == "status --json"));
    }
    // status --json fails: a log line, no row.
    let (ui, _, dir) = window_with_apps_then("maya-broken", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, true);
        maya_on(dir);
        std::fs::write(dir.join("maya-status-fails"), "").unwrap();
    });
    settle("Maya's check", || !maya_calls(&dir).is_empty());
    settle("the check", || !ui.apps.checking.get());
    assert!(ui.apps.maya.borrow().is_none());
    assert!(find_button(ui.apps.list.upcast_ref(), "update-maya").is_none());
    // No recipe: gimbal-maya isn't asked at all.
    let (ui, _, dir) = window_with_apps_then("maya-no-recipe", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, false);
    });
    settle("the first read", || !ui.apps.checking.get());
    assert!(maya_calls(&dir).is_empty());
    assert!(maya_lib_row(&ui).is_none());
}

#[gtk::test]
fn with_ai_off_mayas_update_still_shows() {
    // D16 is about Gimbal's agentic functions; Project Maya is an app the
    // person installed. Its row and its release's own words stay.
    let (ui, _, _) = window_with_apps_then("vanilla-maya", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, true);
        maya_on(dir);
    });
    settle("the row", || {
        find_button(ui.apps.list.upcast_ref(), "update-maya").is_some()
    });
    ui.tabs.set_visible_child_name("library");
    assert_vanilla(&ui, "the Library with Maya's update");
}

// ---- M40: apps update automatically, with a switch per app -----------------

/// Maya's entry in the Store's index, so its page opens.
fn maya_index(dir: &std::path::Path) {
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1,"apps":{},"recipes":{"maya":{"name":"Project Maya",
          "summary":"Runs big AI models on your own AMD graphics cards.","distro":"ubuntu"}}}"#,
    )
    .unwrap();
}

fn auto_switch(ap: &crate::app_page::AppPage, kind: &str) -> Option<adw::SwitchRow> {
    find_widget(ap.kinds.upcast_ref(), &format!("auto-update-{kind}"))
        .and_then(|w| w.downcast::<adw::SwitchRow>().ok())
}

/// The switch on an app's Library row.
fn row_switch(ui: &Ui, id: &str) -> Option<gtk::Switch> {
    find_widget(ui.apps.list.upcast_ref(), &format!("auto-update-{id}"))
        .and_then(|w| w.downcast::<gtk::Switch>().ok())
}

fn auto_file(dir: &std::path::Path) -> gm_core::auto_update::Choices {
    gm_core::auto_update::Choices::parse(
        std::fs::read_to_string(dir.join("auto-update.json"))
            .ok()
            .as_deref(),
    )
    .0
}

fn pinned_file(dir: &std::path::Path) -> gm_core::pinned::Pinned {
    gm_core::pinned::parse(
        std::fs::read_to_string(dir.join("apps-pinned.json"))
            .ok()
            .as_deref(),
    )
}

/// Answers an open AlertDialog (its `response` signal).
fn answer_dialog(d: &adw::AlertDialog, response: &str) {
    let _: () = glib::object::ObjectExt::emit_by_name(d, "response", &[&response]);
}

fn row_subtitle(ui: &Ui, title: &str) -> String {
    rows(&ui.apps.list)
        .iter()
        .find(|r| r.title() == title)
        .map(|r| r.subtitle().unwrap_or_default().to_string())
        .unwrap_or_default()
}

#[gtk::test]
fn a_flatpak_has_update_automatically_and_update_still_works_when_off() {
    use gm_system::flatpak::testing::row;
    let mut f = PathBuf::new();
    let (ui, _, dir) = window_with_apps_then("auto-flatpak", "no-device\n", |dir| {
        f = search_fixture(dir);
        std::fs::write(
            f.join("apps.tsv"),
            row(
                "org.localsend.localsend_app",
                "LocalSend",
                "1.18.2",
                "system",
            ),
        )
        .unwrap();
        std::fs::write(
            f.join("updates.tsv"),
            "org.localsend.localsend_app\t1.19.0\tstable\tx86_64\tflathub\tapp/org.localsend.localsend_app/x86_64/stable\n",
        )
        .unwrap();
        // A NixOS app updates with Gimbal OS.
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
    });
    settle("the update", || {
        row_subtitle(&ui, "LocalSend").contains("Update available")
    });
    // The switch is on the Library row itself, on by default (M45: every
    // Library kind has one).
    const ID: &str = "org.localsend.localsend_app";
    let switch = row_switch(&ui, ID).expect("the row's switch");
    assert!(switch.is_active(), "on by default");
    assert_eq!(
        switch.tooltip_text().as_deref(),
        Some("Update LocalSend automatically")
    );
    let nix_switch = row_switch(&ui, "moonlight-qt").expect("a NixOS app's switch");
    assert!(nix_switch.is_active());
    switch.set_active(false);
    assert_eq!(auto_file(&dir).off, [ID]);
    settle("the redraw", || {
        row_switch(&ui, ID).is_some_and(|s| !s.is_active())
    });
    // M45: off means pinned. The row says so and offers Check for update
    // instead of a normal Update; the app page agrees.
    settle("the mask", || {
        std::fs::read_to_string(f.join("calls.log"))
            .unwrap_or_default()
            .contains(&format!("mask --system {ID}"))
    });
    settle("the pinned row", || {
        row_subtitle(&ui, "LocalSend").contains("Pinned at 1.18.2")
    });
    let pinned_line = row_subtitle(&ui, "LocalSend");
    assert!(
        pinned_line.contains(
            "Pinned at 1.18.2. It won't get updates, including security fixes, until you update it."
        ),
        "{pinned_line}"
    );
    assert!(!pinned_line.contains("Update available: version 1.19.0"));
    assert!(find_button(ui.apps.list.upcast_ref(), &format!("update-flatpak-{ID}")).is_none());
    assert!(find_button(ui.apps.list.upcast_ref(), &format!("check-update-{ID}")).is_some());
    let ap = open_installed(&ui, "LocalSend");
    let page_switch = auto_switch(&ap, "flatpak").expect("Update automatically");
    assert!(!page_switch.is_active());
    assert_eq!(page_switch.title(), "Update automatically");
    assert!(find_widget(ap.kinds.upcast_ref(), "updates-with-os").is_none());
    ui.apps.library_nav.pop();
    // R3: Check for update asks Flathub now, and says what it found.
    find_button(ui.apps.list.upcast_ref(), &format!("check-update-{ID}"))
        .unwrap()
        .emit_clicked();
    settle("the check result", || {
        row_subtitle(&ui, "LocalSend").contains("Update available: 1.18.2 → 1.19.0")
    });
    // R4: Update installs only that app (unmask, update, mask again) and
    // it stays pinned.
    find_button(ui.apps.list.upcast_ref(), &format!("update-{ID}"))
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    settle("the row", || {
        row_subtitle(&ui, "LocalSend").starts_with("Flatpak · version 1.19.0")
    });
    let calls_text = std::fs::read_to_string(f.join("calls.log")).unwrap_or_default();
    assert!(
        calls_text.contains(&format!("mask --remove --system {ID}")),
        "{calls_text}"
    );
    assert!(calls_text.contains(
        "update --system --noninteractive -y app/org.localsend.localsend_app/x86_64/stable"
    ));
    assert!(
        calls_text
            .lines()
            .any(|l| l == format!("mask --system {ID}"))
    );
    assert!(!row_switch(&ui, ID).unwrap().is_active(), "still off");
    assert!(row_subtitle(&ui, "LocalSend").contains("Pinned at 1.19.0"));
    // Back on, from the app's page this time: unpinned, nothing installs.
    let ap = open_installed(&ui, "LocalSend");
    auto_switch(&ap, "flatpak").unwrap().set_active(true);
    assert_eq!(auto_file(&dir).on, [ID]);
    assert!(auto_file(&dir).off.is_empty());
    settle("the row", || {
        row_switch(&ui, ID).is_some_and(|s| s.is_active())
    });
    assert!(
        std::fs::read_to_string(f.join("calls.log"))
            .unwrap_or_default()
            .contains(&format!("mask --remove --system {ID}"))
    );

    // Every Library kind has the switch now; no "Updates with Gimbal OS".
    ui.apps.library_nav.pop();
    let ap = open_installed(&ui, "Moonlight");
    assert!(find_widget(ap.kinds.upcast_ref(), "updates-with-os").is_none());
    assert!(auto_switch(&ap, "nix").is_some());
    assert!(!find_label(ap.kinds.upcast_ref(), "Updates with Gimbal OS"));
}

#[gtk::test]
fn mayas_switch_starts_off_for_a_new_setup_and_turns_on() {
    let (ui, _, dir) = window_with_apps_then("auto-maya", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, true);
        maya_index(dir);
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    crate::apps_page::refresh(&ui.apps);
    settle("Maya's row", || row_switch(&ui, "maya").is_some());
    assert!(!row_switch(&ui, "maya").unwrap().is_active());
    assert!(
        auto_file(&dir).maya_carried,
        "the carry-over ran once, with no clone"
    );
    let ap = open_installed(&ui, "Project Maya");
    let switch = auto_switch(&ap, "recipe").expect("Maya's switch");
    assert!(!switch.is_active());
    switch.set_active(true);
    assert_eq!(auto_file(&dir).on, ["maya"]);
    settle("the Library row", || {
        row_switch(&ui, "maya").is_some_and(|s| s.is_active())
    });
    // R5: switching on joins the next Check for updates (nothing installs
    // at the moment of switching on). The default off was pinned, so the
    // first check skipped it; asking now finds its update.
    assert!(!maya_calls(&dir).iter().any(|c| c.starts_with("update")));
    crate::apps_page::check_updates(&ui.apps, true);
    settle("the check", || !ui.apps.checking.get());
    settle("the row", || {
        find_button(ui.apps.list.upcast_ref(), "update-maya").is_some()
    });
}

#[gtk::test]
fn a_maya_set_up_before_m40_stays_on() {
    let (ui, _, _) = window_with_apps_then("auto-maya-carried", "no-device\n", |dir| {
        maya_fixture(dir, MAYA_NEWER, true);
        maya_index(dir);
        std::fs::create_dir_all(dir.join("data/gimbal-maya/project-maya/.git")).unwrap();
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    crate::apps_page::refresh(&ui.apps);
    settle("Maya's row", || {
        find_button(ui.apps.list.upcast_ref(), "update-maya").is_some()
    });
    assert!(row_switch(&ui, "maya").unwrap().is_active());
    let ap = open_installed(&ui, "Project Maya");
    assert!(auto_switch(&ap, "recipe").unwrap().is_active());
}

#[gtk::test]
fn deb_updates_built_into_the_prepare_say_ready_and_update_now_is_offered() {
    let (ui, _, dir) = window_with_apps_then("auto-ready", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
        system_fixture(dir, OLD_REV);
        std::fs::create_dir_all(dir.join("prepared")).unwrap();
        std::fs::write(
            dir.join("prepared/state.json"),
            format!(
                r#"{{"rev":"{OLD_REV}","time":1,"ok":true,"message":"Ready to install","apps":[{{"id":"slack-desktop","name":"Slack","version":"4.54.1"}}]}}"#
            ),
        )
        .unwrap();
        // Last week's automatic update for Mystery didn't work.
        std::fs::write(
            dir.join("auto-updates.json"),
            r#"{"week_start":1,"updated":[],"failed":[{"id":"mystery-app","name":"Mystery","reason":"The download wasn't what Gimbal expected."}]}"#,
        )
        .unwrap();
    });
    settle("the check", || {
        deb_subtitle(&ui, "Slack").contains("Update available: version 4.54.1")
    });
    assert!(
        deb_subtitle(&ui, "Slack").ends_with(
            "Update available: version 4.54.1 · Ready: installs with the next Gimbal OS update"
        ),
        "{}",
        deb_subtitle(&ui, "Slack")
    );
    let (_, subtitle) = system_lines(&ui);
    assert_eq!(subtitle, "This is the latest version.");
    settle("Update now", || ui.apps.system.update.is_visible());
    assert_eq!(
        ui.apps.system.prepared.title(),
        "App updates are ready to install: Slack 4.54.1."
    );
    // Its own Update still works first.
    assert!(find_button(ui.apps.list.upcast_ref(), "update-slack-desktop").is_some());
    // Switched off (pinned, M45), it isn't "ready" any more.
    row_switch(&ui, "slack-desktop").unwrap().set_active(false);
    settle("the pinned row", || {
        deb_subtitle(&ui, "Slack").contains(
            "Pinned at 4.53.292. It won't get updates, including security fixes, until you update it.",
        )
    });
    assert!(!deb_subtitle(&ui, "Slack").contains("Ready:"));
    settle("the switch", || {
        row_switch(&ui, "slack-desktop").is_some_and(|s| !s.is_active())
    });
    let _ = dir;
}

#[gtk::test]
fn searching_automatic_updates_opens_the_library() {
    let (ui, _) = window("search-auto-updates", "no-device\n");
    search_for(&ui, "automatic updates");
    assert_eq!(result_titles(&ui), ["Library"]);
    ui.results.row_at_index(0).unwrap().emit_activate();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("library"));
}

#[gtk::test]
fn update_apps_automatically_sets_every_app() {
    use gm_system::flatpak::testing::row;
    let (ui, _, dir) = window_with_apps_then("auto-all", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
        let f = flatpak_fixture(
            dir,
            &(row(
                "org.localsend.localsend_app",
                "LocalSend",
                "1.18.2",
                "system",
            ) + &row("com.spotify.Client", "Spotify", "1.2.90", "system")),
        );
        let _ = f;
    });
    settle("the rows", || {
        row_switch(&ui, "com.spotify.Client").is_some() && row_switch(&ui, "webex").is_some()
    });
    assert!(ui.apps.auto_all_list.is_visible());
    assert!(ui.apps.auto_all.is_active(), "every app is on by default");
    let ids = [
        "slack-desktop",
        "webex",
        "mystery-app",
        "org.localsend.localsend_app",
        "com.spotify.Client",
    ];
    // All off: R8 asks first, with one confirmation that says every app
    // will be pinned. Cancel changes nothing.
    ui.apps.auto_all.set_active(false);
    let confirm = ui
        .apps
        .auto_confirm
        .borrow()
        .clone()
        .expect("R8 confirmation");
    assert!(
        confirm
            .heading()
            .unwrap_or_default()
            .contains("Turn off automatic updates")
    );
    assert!(confirm.body().contains("pinned at its current version"));
    answer_dialog(&confirm, "cancel");
    settle("the switch back on", || ui.apps.auto_all.is_active());
    assert!(
        ids.iter()
            .all(|id| row_switch(&ui, id).is_some_and(|s| s.is_active()))
    );
    assert!(auto_file(&dir).off.is_empty());
    assert!(pinned_file(&dir).is_empty());
    ui.apps.auto_all.set_active(false);
    let confirm = ui
        .apps
        .auto_confirm
        .borrow()
        .clone()
        .expect("R8 confirmation");
    answer_dialog(&confirm, "off");
    settle("the rows", || {
        ids.iter()
            .all(|id| row_switch(&ui, id).is_some_and(|s| !s.is_active()))
    });
    let mut off = auto_file(&dir).off;
    off.sort();
    let mut want: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(off, want);
    // Every system-managed app got a pin entry (the Flatpaks are masked).
    let pinned = pinned_file(&dir);
    for id in ["slack-desktop", "webex", "mystery-app"] {
        assert!(pinned.contains_key(id), "no pin for {id}");
    }
    settle("the masks", || {
        let calls =
            std::fs::read_to_string(flatpak_fixture_dir(&ui).join("calls.log")).unwrap_or_default();
        calls.contains("mask --system org.localsend.localsend_app")
            && calls.contains("mask --system com.spotify.Client")
    });
    // One on: not every app, so the switch for all stays off and nothing
    // else changes.
    row_switch(&ui, "com.spotify.Client")
        .unwrap()
        .set_active(true);
    settle("the redraw", || {
        row_switch(&ui, "com.spotify.Client").is_some_and(|s| s.is_active())
    });
    assert!(!ui.apps.auto_all.is_active());
    assert!(!row_switch(&ui, "webex").unwrap().is_active());
    // All on.
    ui.apps.auto_all.set_active(true);
    settle("the rows", || {
        ids.iter()
            .all(|id| row_switch(&ui, id).is_some_and(|s| s.is_active()))
    });
    assert!(auto_file(&dir).off.is_empty());
    assert_eq!(auto_file(&dir).on.len(), ids.len());
    assert!(ui.apps.auto_all.is_active());
    assert!(pinned_file(&dir).is_empty(), "turning all on unpins them");
    settle("the unmask", || {
        std::fs::read_to_string(flatpak_fixture_dir(&ui).join("calls.log"))
            .unwrap_or_default()
            .matches("mask --remove --system com.spotify.Client")
            .count()
            >= 2
    });
}

#[gtk::test]
fn every_library_app_has_a_switch_for_all() {
    let (ui, _, _) = window_with_apps_then("auto-all-none", "no-device\n", |dir| {
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
    });
    settle("the list", || !rows(&ui.apps.list).is_empty());
    assert!(
        ui.apps.auto_all_list.is_visible(),
        "M45: even a NixOS app has a switch"
    );
    assert!(row_switch(&ui, "moonlight-qt").is_some());
}

fn flatpak_fixture_dir(ui: &Ui) -> PathBuf {
    match &ui.apps.source {
        crate::apps_page::Source::Fake(dir) => dir.join("flatpak"),
        crate::apps_page::Source::System => unreachable!(),
    }
}

#[gtk::test]
fn a_pinned_nixos_app_checks_for_updates_and_updates_staying_pinned() {
    let (ui, _, dir) = window_with_apps_then("pinned-nix", "no-device\n", |dir| {
        versions_fixture(dir);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
        // The newest Gimbal OS's index has Moonlight 6.3.0 and names its
        // package set.
        std::fs::write(
            dir.join("newest-nixpkgs-apps.json"),
            r#"{"version":1,"flathub":{
              "com.moonlight_stream.Moonlight":{"attr":"moonlight-qt","name":"Moonlight","version":"6.3.0","latestVersion":"6.3.0","pname":"moonlight-qt"}},
              "inputs":{"nixpkgs":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC="}}}"#,
        )
        .unwrap();
    });
    settle("the row", || row_switch(&ui, "moonlight-qt").is_some());
    // On by default: no pinned words and no Check for update button.
    assert!(!row_subtitle(&ui, "Moonlight").contains("Pinned"));
    assert!(find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt").is_none());
    // Turn the switch off: pinned, with the pin entry at its current version.
    row_switch(&ui, "moonlight-qt").unwrap().set_active(false);
    settle("the pinned row", || {
        row_subtitle(&ui, "Moonlight").contains("Pinned at 6.2.0")
    });
    let pinned = pinned_file(&dir);
    let entry = pinned.get("moonlight-qt").expect("apps-pinned.json entry");
    assert!(!entry.rev.is_empty() && entry.nar_hash.starts_with("sha256-"));
    assert!(find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt").is_some());
    // R3: Check for update says what the newest Gimbal OS has.
    find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt")
        .unwrap()
        .emit_clicked();
    settle("the check result", || {
        row_subtitle(&ui, "Moonlight").contains("Update available: 6.2.0 → 6.3.0")
    });
    // R4: Update installs only that app and it stays pinned.
    find_button(ui.apps.list.upcast_ref(), "update-moonlight-qt")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    settle("the new version", || {
        row_subtitle(&ui, "Moonlight").contains("Pinned at 6.3.0")
    });
    assert!(!row_switch(&ui, "moonlight-qt").unwrap().is_active());
    assert_eq!(pinned_file(&dir)["moonlight-qt"].version, "6.3.0");
    let apps = gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap();
    assert_eq!(apps.nix("moonlight-qt").unwrap().version, "6.3.0");
    // R3's other answer: up to date.
    find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt")
        .unwrap()
        .emit_clicked();
    settle("up to date", || {
        row_subtitle(&ui, "Moonlight").contains("Up to date (6.3.0)")
    });
    // Turning the switch back on unpins: the entry goes, nothing installs.
    row_switch(&ui, "moonlight-qt").unwrap().set_active(true);
    settle("unpinned", || {
        !row_subtitle(&ui, "Moonlight").contains("Pinned")
    });
    assert!(!pinned_file(&dir).contains_key("moonlight-qt"));
}

#[gtk::test]
fn a_pinned_row_says_up_to_date_and_an_unpinned_row_has_no_check_button() {
    let (ui, _, dir) = window_with_apps_then("pinned-up-to-date", "no-device\n", |dir| {
        versions_fixture(dir);
        // The installed system is the newest one, so its own index is fine.
        system_fixture(dir, OLD_REV);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[
              {"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"},
              {"attr":"spotify","name":"Spotify","version":"1.2.95"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("auto-update.json"),
            r#"{"version":1,"off":["spotify"],"maya_carried":true}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("apps-pinned.json"),
            r#"{"spotify":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=","version":"1.2.95"}}"#,
        )
        .unwrap();
    });
    settle("the rows", || {
        row_switch(&ui, "spotify").is_some() && row_switch(&ui, "moonlight-qt").is_some()
    });
    // M40's off choice carried over as pinned (R6).
    assert!(!row_switch(&ui, "spotify").unwrap().is_active());
    let line = row_subtitle(&ui, "Spotify");
    assert!(
        line.contains(
            "Pinned at 1.2.95. It won't get updates, including security fixes, until you update it."
        ),
        "{line}"
    );
    assert!(find_button(ui.apps.list.upcast_ref(), "check-update-spotify").is_some());
    assert!(find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt").is_none());
    find_button(ui.apps.list.upcast_ref(), "check-update-spotify")
        .unwrap()
        .emit_clicked();
    settle("up to date", || {
        row_subtitle(&ui, "Spotify").contains("Up to date (1.2.95)")
    });
    let _ = dir;
}

/// M45 F2: a pinned system Flatpak whose mask is already there: the start-up
/// sync changes nothing (no `flatpak mask --system <id>`).
#[gtk::test]
fn a_pinned_system_flatpak_already_masked_runs_no_mask_command_at_start() {
    use gm_system::flatpak::testing::row;
    let mut f = PathBuf::new();
    let (ui, _, _dir) = window_with_apps_then("pinned-flatpak-masked", "no-device\n", |dir| {
        f = flatpak_fixture(
            dir,
            &row(
                "org.localsend.localsend_app",
                "LocalSend",
                "1.18.2",
                "system",
            ),
        );
        std::fs::create_dir_all(f.join("masks-system")).unwrap();
        std::fs::write(f.join("masks-system/org.localsend.localsend_app"), "").unwrap();
        std::fs::write(
            dir.join("auto-update.json"),
            r#"{"version":1,"off":["org.localsend.localsend_app"],"maya_carried":true}"#,
        )
        .unwrap();
    });
    settle("the pinned row", || {
        row_subtitle(&ui, "LocalSend").contains("Pinned at 1.18.2")
    });
    assert!(
        !row_switch(&ui, "org.localsend.localsend_app")
            .unwrap()
            .is_active()
    );
    let calls = std::fs::read_to_string(f.join("calls.log")).unwrap_or_default();
    assert!(
        !calls
            .lines()
            .any(|l| l == "mask --system org.localsend.localsend_app"),
        "already masked: no mask command at start-up:\n{calls}"
    );
}

/// M45 F3: R8 with a fake whose pin fails for one app out of three: the other
/// two are pinned, just that switch goes back on, and the reason is on its row.
#[gtk::test]
fn a_failed_pin_puts_only_that_switch_back_on_with_the_reason() {
    let (ui, _, dir) = window_with_apps_then("pin-partial", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
        std::fs::write(
            dir.join("pin-fail"),
            "webex\tIts package set isn't in this computer's setup.\n",
        )
        .unwrap();
    });
    settle("the rows", || {
        row_switch(&ui, "slack-desktop").is_some()
            && row_switch(&ui, "webex").is_some()
            && row_switch(&ui, "mystery-app").is_some()
    });
    ui.apps.auto_all.set_active(false);
    let confirm = ui
        .apps
        .auto_confirm
        .borrow()
        .clone()
        .expect("R8 confirmation");
    answer_dialog(&confirm, "off");
    settle("the two pinned and the failed switch back on", || {
        let slack = row_switch(&ui, "slack-desktop").is_some_and(|s| !s.is_active());
        let webex = row_switch(&ui, "webex").is_some_and(|s| s.is_active());
        let mystery = row_switch(&ui, "mystery-app").is_some_and(|s| !s.is_active());
        slack && webex && mystery
    });
    let pinned = pinned_file(&dir);
    assert!(pinned.contains_key("slack-desktop"));
    assert!(pinned.contains_key("mystery-app"));
    assert!(!pinned.contains_key("webex"), "the failed one isn't pinned");
    let auto = auto_file(&dir);
    assert!(auto.is_on(gm_core::auto_update::Switch::Deb, "webex"));
    assert!(!auto.is_on(gm_core::auto_update::Switch::Deb, "slack-desktop"));
    let line = deb_subtitle(&ui, "Webex");
    assert!(
        line.contains("Couldn't pin it: Its package set isn't in this computer's setup."),
        "{line}"
    );
    assert!(!line.contains("Pinned at"), "{line}");
    assert!(deb_subtitle(&ui, "Slack").contains("Pinned at 4.53.292"));
    assert!(!ui.apps.auto_all.is_active());
}

/// M45 F3/R6: a carried-over off choice whose pin fails puts its switch back
/// on and shows the reason; the next refresh doesn't retry it.
#[gtk::test]
fn a_failed_carried_over_pin_shows_its_reason_and_isnt_retried() {
    let (ui, _, dir) = window_with_apps_then("pin-sync-fails", "no-device\n", |dir| {
        versions_fixture(dir);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("auto-update.json"),
            r#"{"version":1,"off":["moonlight-qt"],"maya_carried":true}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("pin-fail"),
            "moonlight-qt\tThis computer's Gimbal OS setup doesn't name its package set.\n",
        )
        .unwrap();
    });
    settle("the failed pin put the switch back on", || {
        row_switch(&ui, "moonlight-qt").is_some_and(|s| s.is_active())
    });
    let line = row_subtitle(&ui, "Moonlight");
    assert!(
        line.contains(
            "Couldn't pin it: This computer's Gimbal OS setup doesn't name its package set."
        ),
        "{line}"
    );
    assert!(!line.contains("Pinned at"), "{line}");
    assert!(pinned_file(&dir).is_empty());
    assert!(auto_file(&dir).is_on(gm_core::auto_update::Switch::Nix, "moonlight-qt"));
    // No retry on the next refresh, even though the failure is gone.
    std::fs::remove_file(dir.join("pin-fail")).unwrap();
    crate::apps_page::refresh(&ui.apps);
    for _ in 0..50 {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(row_switch(&ui, "moonlight-qt").is_some_and(|s| s.is_active()));
    assert!(pinned_file(&dir).is_empty());
    assert!(row_subtitle(&ui, "Moonlight").contains("Couldn't pin it:"));
}

/// M45 F3: while a pin is being written its switch is insensitive.
#[gtk::test]
fn a_pin_being_written_makes_its_switch_insensitive() {
    let (ui, _, dir) = window_with_apps_then("pin-slow", "no-device\n", |dir| {
        versions_fixture(dir);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("pin-slow"), "").unwrap();
    });
    settle("the row", || row_switch(&ui, "moonlight-qt").is_some());
    row_switch(&ui, "moonlight-qt").unwrap().set_active(false);
    settle("the switch insensitive while writing", || {
        row_switch(&ui, "moonlight-qt").is_some_and(|s| !s.is_sensitive())
    });
    settle("the pin written", || {
        row_subtitle(&ui, "Moonlight").contains("Pinned at 6.2.0")
    });
    settle("the switch sensitive again", || {
        row_switch(&ui, "moonlight-qt").is_some_and(|s| s.is_sensitive() && !s.is_active())
    });
    assert!(!pinned_file(&dir).is_empty());
    let _ = &dir;
}

/// M45 F4: a pinned install command's row and check show package versions,
/// find which package is newer, update it, and then say up to date.
#[gtk::test]
fn a_pinned_install_command_checks_package_versions_both_answers() {
    let (ui, _, dir) = window_with_apps_then("pinned-command", "no-device\n", |dir| {
        std::fs::write(
            dir.join("nixpkgs-apps.json"),
            r#"{"version":1,"apps":{},"commands":{},"recipes":{},"debPackages":{
              "ripgrep":{"kind":"program","provides":["ripgrep-14.1.1"],
                "packages":[{"name":"ripgrep","version":"14.1.1"}]},
              "jq":{"kind":"program","provides":["jq-1.7.1"],
                "packages":[{"name":"jq","version":"1.7.1"}]}}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("nixpkgs-packages.json"),
            r#"{"version":1,"rev":"x","packages":{}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"translated":[{"id":"command-test","name":"Test","insteadOf":"","debs":["ripgrep","jq"],"packages":[],"libraries":[]}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("newest-nixpkgs-apps.json"),
            r#"{"version":1,"debPackages":{
              "ripgrep":{"kind":"program","provides":["ripgrep-14.2.0"],
                "packages":[{"name":"ripgrep","version":"14.2.0"}]},
              "jq":{"kind":"program","provides":["jq-1.7.1"],
                "packages":[{"name":"jq","version":"1.7.1"}]}},
              "inputs":{"nixpkgs":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC="}}}"#,
        )
        .unwrap();
    });
    settle("the row", || row_switch(&ui, "command-test").is_some());
    let title = "Packages for Test";
    row_switch(&ui, "command-test").unwrap().set_active(false);
    settle("the pinned row", || {
        row_subtitle(&ui, title).contains(
            "Pinned at its current versions (jq 1.7.1, ripgrep 14.1.1). It won't get updates, including security fixes, until you update it.",
        )
    });
    find_button(ui.apps.list.upcast_ref(), "check-update-command-test")
        .unwrap()
        .emit_clicked();
    settle("the newer package named", || {
        row_subtitle(&ui, title).contains("Update available: ripgrep 14.1.1 → 14.2.0")
    });
    find_button(ui.apps.list.upcast_ref(), "update-command-test")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    settle("the new version pinned", || {
        row_subtitle(&ui, title)
            .contains("Pinned at its current versions (jq 1.7.1, ripgrep 14.2.0)")
    });
    assert_eq!(
        pinned_file(&dir)["command-test"].version,
        "jq 1.7.1, ripgrep 14.2.0"
    );
    find_button(ui.apps.list.upcast_ref(), "check-update-command-test")
        .unwrap()
        .emit_clicked();
    settle("up to date", || {
        row_subtitle(&ui, title).contains("Up to date (jq 1.7.1, ripgrep 14.2.0)")
    });
}

/// M45 F6/per-app: a pinned .deb checks and updates, staying pinned.
#[gtk::test]
fn a_pinned_deb_checks_updates_and_stays_pinned() {
    let (ui, _, dir) = window_with_apps_then("pinned-deb", "no-device\n", |dir| {
        deb_updates_fixture(dir, "slack-desktop-4.54.1-amd64.deb");
    });
    settle("the row", || row_switch(&ui, "slack-desktop").is_some());
    row_switch(&ui, "slack-desktop").unwrap().set_active(false);
    settle("pinned", || {
        deb_subtitle(&ui, "Slack").contains("Pinned at 4.53.292")
    });
    find_button(ui.apps.list.upcast_ref(), "check-update-slack-desktop")
        .unwrap()
        .emit_clicked();
    settle("update available", || {
        deb_subtitle(&ui, "Slack").contains("Update available: 4.53.292 → 4.54.1")
    });
    find_button(ui.apps.list.upcast_ref(), "update-slack-desktop")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    settle("pinned at the new version", || {
        deb_subtitle(&ui, "Slack").contains("Pinned at 4.54.1")
    });
    assert_eq!(pinned_file(&dir)["slack-desktop"].version, "4.54.1");
}

/// M45 F6/per-app: a pinned AppImage checks and updates, staying pinned.
#[gtk::test]
fn a_pinned_appimage_checks_updates_and_stays_pinned() {
    let (ui, _, dir) = window_with_apps("pinned-appimage", "no-device\n");
    let file = appimage(&dir, "org.example.Tool", "Example Tool", "2.4.1", 2);
    appimage_preview(&ui, &file)
        .dialog
        .emit_by_name::<()>("response", &[&"add"]);
    assert!(finish(&ui).ok);
    settle("the row", || row_switch(&ui, "org.example.Tool").is_some());
    row_switch(&ui, "org.example.Tool")
        .unwrap()
        .set_active(false);
    settle("pinned", || {
        row_subtitle(&ui, "Example Tool").contains("Pinned at 2.4.1")
    });
    std::fs::write(
        dir.join("updates.json"),
        r#"{"org.example.Tool":{"version":"2.5.0","url":"https://example.com/Tool-2.5.0-x86_64.AppImage","file_name":"Tool-2.5.0-x86_64.AppImage"}}"#,
    )
    .unwrap();
    find_button(ui.apps.list.upcast_ref(), "check-update-org.example.Tool")
        .unwrap()
        .emit_clicked();
    settle("update available", || {
        row_subtitle(&ui, "Example Tool").contains("Update available: 2.4.1 → 2.5.0")
    });
    find_button(ui.apps.list.upcast_ref(), "update-org.example.Tool")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    settle("pinned at the new version", || {
        row_subtitle(&ui, "Example Tool").contains("Pinned at 2.5.0")
    });
    assert_eq!(pinned_file(&dir)["org.example.Tool"].version, "2.5.0");
}

/// M45 F5: while a check runs it says so and its button is insensitive; a
/// double click starts one check; an offline check says it couldn't check,
/// never "Up to date".
#[gtk::test]
fn a_pinned_check_shows_progress_runs_once_and_says_offline() {
    let (ui, _, dir) = window_with_apps_then("pinned-check-progress", "no-device\n", |dir| {
        versions_fixture(dir);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("auto-update.json"),
            r#"{"version":1,"off":["moonlight-qt"],"maya_carried":true}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("apps-pinned.json"),
            r#"{"moonlight-qt":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=","version":"6.2.0"}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("newest-nixpkgs-apps.json"),
            r#"{"version":1,"flathub":{
              "com.moonlight_stream.Moonlight":{"attr":"moonlight-qt","name":"Moonlight","version":"6.3.0","latestVersion":"6.3.0","pname":"moonlight-qt"}},
              "inputs":{"nixpkgs":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC="}}}"#,
        )
        .unwrap();
    });
    settle("the pinned row", || {
        row_subtitle(&ui, "Moonlight").contains("Pinned at 6.2.0")
            && find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt").is_some()
    });
    crate::pinned_ui::NEWEST_INDEX_READS.store(0, std::sync::atomic::Ordering::SeqCst);
    find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt")
        .unwrap()
        .emit_clicked();
    // Immediately (before the next main-loop turn): the row says it is
    // checking and the button is insensitive; a second click does nothing.
    let line = row_subtitle(&ui, "Moonlight");
    assert!(line.contains("Checking for an update…"), "{line}");
    let button = find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt").unwrap();
    assert!(
        !button.is_sensitive(),
        "the button is insensitive while checking"
    );
    button.emit_clicked();
    settle("the check result", || {
        row_subtitle(&ui, "Moonlight").contains("Update available: 6.2.0 → 6.3.0")
    });
    assert_eq!(
        crate::pinned_ui::NEWEST_INDEX_READS.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a double click started only one check"
    );
    let _ = dir;
}

#[gtk::test]
fn an_offline_pinned_check_says_it_couldnt_check() {
    let (ui, _, _dir) = window_with_apps_then("pinned-check-offline", "no-device\n", |dir| {
        versions_fixture(dir);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("auto-update.json"),
            r#"{"version":1,"off":["moonlight-qt"],"maya_carried":true}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("apps-pinned.json"),
            r#"{"moonlight-qt":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=","version":"6.2.0"}}"#,
        )
        .unwrap();
    });
    settle("the pinned row", || {
        row_subtitle(&ui, "Moonlight").contains("Pinned at 6.2.0")
            && find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt").is_some()
    });
    find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt")
        .unwrap()
        .emit_clicked();
    settle("the offline answer", || {
        row_subtitle(&ui, "Moonlight").starts_with("NixOS version · Pinned at 6.2.0")
            && row_subtitle(&ui, "Moonlight").contains("Couldn't check for an update:")
    });
    let line = row_subtitle(&ui, "Moonlight");
    assert!(line.contains("Couldn't check for an update:"), "{line}");
    assert!(line.contains("no connection"), "{line}");
    assert!(!line.contains("Up to date"), "{line}");
}

#[gtk::test]
fn a_missing_newest_index_never_says_up_to_date() {
    let (ui, _, _dir) = window_with_apps_then("pinned-check-no-index", "no-device\n", |dir| {
        versions_fixture(dir);
        // The installed system isn't the newest one, and the newest index
        // isn't there: it must not compare against the installed index.
        system_fixture(dir, NEW_REV);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version":1,"nixpkgs":[{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("auto-update.json"),
            r#"{"version":1,"off":["moonlight-qt"],"maya_carried":true}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("apps-pinned.json"),
            r#"{"moonlight-qt":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=","version":"6.2.0"}}"#,
        )
        .unwrap();
    });
    settle("the pinned row", || {
        row_subtitle(&ui, "Moonlight").contains("Pinned at 6.2.0")
            && find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt").is_some()
    });
    find_button(ui.apps.list.upcast_ref(), "check-update-moonlight-qt")
        .unwrap()
        .emit_clicked();
    settle("the couldn't-check answer", || {
        row_subtitle(&ui, "Moonlight").contains("Couldn't check for an update:")
    });
    let line = row_subtitle(&ui, "Moonlight");
    assert!(!line.contains("Up to date"), "{line}");
}

// ------------------------------------------------------------ AI2 + AI3 Local AI

/// AI on, and a computer with: a models folder (Gemma with its projector
/// and a note of the person's), Maya's folder (recorded `gimbal-maya
/// models` and `delete-plan` answers), llama.cpp installed, and a folder on
/// a drive that isn't connected (from the last scan's catalog).
fn local_ai_fixture(dir: &std::path::Path) {
    use gimbal_ai::gguf::test_file;
    std::fs::write(dir.join("agents.json"), r#"{"enabled": true}"#).unwrap();
    let home = dir.join("ai-home");
    let models = home.join("Models");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(
        models.join("Gemma-4-E4B-it-Q4_K_M.gguf"),
        test_file::model("Gemma 4 E4B", "gemma4", 15, 131_072, 5000),
    )
    .unwrap();
    std::fs::write(
        models.join("mmproj-Gemma-4-E4B-F16.gguf"),
        test_file::model("proj", "clip", 1, 0, 100),
    )
    .unwrap();
    std::fs::write(models.join("notes.txt"), "mine").unwrap();
    let maya = home.join("Maya-models/Qwen4-35B-A3B");
    std::fs::create_dir_all(maya.join("pack")).unwrap();
    std::fs::write(maya.join("pack/model.fitq"), [0u8; 64]).unwrap();
    std::fs::create_dir_all(dir.join("gimbal-maya")).unwrap();
    std::fs::write(
        dir.join("gimbal-maya/settings.json"),
        format!(r#"{{"models": "{}"}}"#, home.join("Maya-models").display()),
    )
    .unwrap();
    let gone = PathBuf::from("/run/media/gimbal-test/Gone/Models");
    let mut s = gimbal_ai::Settings::default();
    s.add_folder(&models, false);
    s.add_folder(&gone, true);
    let dirs = gimbal_ai::Dirs::under(&home);
    s.save(&dirs.settings()).unwrap();
    let mut old = gimbal_ai::Model::stub("path:/run/media/gimbal-test/Gone/Models/old.gguf");
    old.name = "Old Model".into();
    old.size = 4_000_000_000;
    let catalog = gimbal_ai::catalog::Catalog {
        schema: 1,
        folders: vec![gimbal_ai::catalog::Folder {
            path: gone,
            drive: Some(gimbal_ai::model::DriveRef {
                uuid: Some("gone-uuid".into()),
                mount: "/run/media/gimbal-test/Gone".into(),
                source: "/dev/sdz1".into(),
                name: "Gone drive".into(),
            }),
            models: vec![old],
        }],
    };
    catalog.save(&dirs.catalog()).unwrap();
    let rec = gimbal_ai::sys::Recorded::new(&dir.join("ai-rec"));
    std::fs::create_dir_all(&rec.root).unwrap();
    rec.install("gimbal-maya");
    rec.install("llama-server");
    rec.answer("llama-server --version", "version: 7001 (abc1234)\n");
    rec.answer(
        "gimbal-maya models",
        &format!(
            r#"{{"version": "v1.2.11", "running": false, "models": [{{"name": "maya-qwen4-fitq-4.0bpw",
              "model": "qwen4-35b-a3b", "quant": "FITQ-4.0bpw", "folder": "{}", "context": 1048576,
              "trained_context": 1048576, "bytes": 31097182226, "files": [], "running": false, "ok": true}}]}}"#,
            maya.display()
        ),
    );
    rec.answer(
        "gimbal-maya delete-plan maya-qwen4-fitq-4.0bpw",
        &format!(
            r#"{{"ok": true, "items": [{{"path": "{}", "what": "folder", "bytes": 31097182226, "linked": 0}}],
              "bytes": 31097182226, "shared": [{{"path": "/m/dflash2/d.pack", "what": "drafter", "users": ["maya-other.json"]}}],
              "kept": [], "linked": 0}}"#,
            maya.display()
        ),
    );
}

fn local_ui() -> Rc<Ui> {
    let (ui, _, _) = window_with_apps_then("local-ai", "no-device\n", local_ai_fixture);
    ui
}

fn local_done(ui: &Ui) {
    settle("the scan", || {
        ui.ai.local.found.borrow().as_ref().is_some_and(|f| f.done) && !ui.ai.local.scanning.get()
    });
}

fn open_local(ui: &Ui) {
    crate::window::show_ai(ui);
    crate::ai_tab::show_local(&ui.ai);
    local_done(ui);
}

fn model_row(ui: &Ui, name: &str) -> adw::ExpanderRow {
    ui.ai
        .local
        .model_rows
        .borrow()
        .iter()
        .find(|(m, _)| m.name == name)
        .map(|(_, r)| r.clone())
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn engine_subtitle(ui: &Ui, id: gimbal_ai::EngineId) -> String {
    ui.ai
        .local
        .engine_rows
        .borrow()
        .iter()
        .find(|(e, _)| *e == id)
        .and_then(|(_, r)| r.subtitle())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// AI2: with AI on, the AI tab has a sidebar with Assistant and Local AI;
/// Local AI shows its two groups.
#[gtk::test]
fn the_ai_tab_has_assistant_and_local_ai() {
    let ui = local_ui();
    crate::window::show_ai(&ui);
    spin();
    assert!(ui.ai.split.shows_sidebar());
    assert_eq!(
        ui.ai.content.visible_child_name().as_deref(),
        Some("assistant")
    );
    let mut labels = Vec::new();
    let mut widgets = Vec::new();
    all_widgets(ui.ai.sidebar.upcast_ref(), &mut widgets);
    for w in widgets {
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            labels.push(l.label().to_string());
        }
    }
    assert_eq!(labels, ["Ask", "Assistant", "Local AI", "Tools"]);
    assert_eq!(
        ui.ai.local.scans.get(),
        0,
        "nothing looked at until it opens"
    );
    open_local(&ui);
    assert_eq!(ui.ai.content.visible_child_name().as_deref(), Some("local"));
    assert!(ui.ai.local.models_group.is_mapped() && ui.ai.local.engines_group.is_mapped());
    // Every widget of the section is named for the D16 walk.
    let mut ws = Vec::new();
    all_widgets(ui.ai.local.root.upcast_ref(), &mut ws);
    for w in ws.iter().filter(|w| w.widget_name().starts_with("agent-")) {
        assert!(
            w.widget_name().starts_with("agent-local"),
            "{}",
            w.widget_name()
        );
    }
}

// ------------------------------------------------------------- AI8 Tools (AI-D16)

fn tools_ui(name: &str, tools_json: Option<&str>) -> Rc<Ui> {
    let (ui, _, _) = window_with_apps_then(name, "no-device\n", |dir| {
        let home = dir.join("ai-home");
        std::fs::create_dir_all(home.join(".config/gimbal-ai")).unwrap();
        // The AI switch is Gimbal's own file, beside apps.json (the AI tab's
        // source is the Apps tab's folder in tests).
        std::fs::write(dir.join("agents.json"), r#"{"enabled": true}"#).unwrap();
        if let Some(t) = tools_json {
            std::fs::write(home.join(".config/gimbal-ai/tools.json"), t).unwrap();
        }
    });
    ui
}

fn open_tools(ui: &Rc<Ui>) {
    crate::window::show_ai(ui);
    crate::ai_tab::show_tools(&ui.ai);
    settle("the tools", || ui.ai.tools.root.is_mapped());
    spin();
}

fn tools_apps_dir(ui: &Ui) -> PathBuf {
    match &ui.apps.source {
        crate::apps_page::Source::Fake(d) => d.clone(),
        crate::apps_page::Source::System => unreachable!(),
    }
}

fn tools_home(ui: &Ui) -> PathBuf {
    tools_apps_dir(ui).join("ai-home")
}

fn tools_button(ui: &Ui, name: &str) -> gtk::Button {
    find_widget(ui.ai.tools.root.upcast_ref(), name)
        .unwrap_or_else(|| panic!("no {name}"))
        .downcast::<gtk::Button>()
        .unwrap_or_else(|_| panic!("{name} isn't a button"))
}

/// AI8: every row, from the top: the local tools with Install, the online
/// ones with a key field, the address to copy and each app's way in.
#[gtk::test]
fn the_tools_section_has_every_row() {
    let ui = tools_ui("tools-rows", None);
    crate::window::show_ai(&ui);
    crate::ai_tab::show_tools(&ui.ai);
    spin();
    assert_eq!(ui.ai.content.visible_child_name().as_deref(), Some("tools"));
    for name in [
        "agent-tools",
        "agent-tools-local-searxng",
        "agent-tools-local-camofox",
        "agent-tools-install-searxng",
        "agent-tools-insert-not-there",
    ] {
        let found = find_widget(ui.ai.tools.root.upcast_ref(), name);
        if name == "agent-tools-insert-not-there" {
            assert!(found.is_none());
            continue;
        }
        assert!(found.is_some(), "no {name}");
    }
    for id in ["tavily", "brave", "exa", "firecrawl"] {
        assert!(
            find_widget(
                ui.ai.tools.root.upcast_ref(),
                &format!("agent-tools-key-{id}")
            )
            .is_some(),
            "no key field for {id}"
        );
    }
    // The address, and each app's own.
    let address = named_row(ui.ai.tools.root.upcast_ref(), "agent-tools-address");
    assert_eq!(
        address.subtitle().unwrap_or_default().as_str(),
        "http://127.0.0.1:13300/mcp"
    );
    // Copy takes what the row shows (G3).
    assert_eq!(
        ui.ai.tools.address_text.borrow().as_str(),
        address.subtitle().unwrap_or_default().as_str()
    );
    for (app, _) in crate::ai_tools::APPS {
        assert!(
            find_widget(
                ui.ai.tools.root.upcast_ref(),
                &format!("agent-tools-how-{app}")
            )
            .is_some(),
            "no How to add it for {app}"
        );
        assert!(
            find_widget(
                ui.ai.tools.root.upcast_ref(),
                &format!("agent-tools-choose-{app}")
            )
            .is_some(),
            "no Choose tools… for {app}"
        );
    }
    // No default dropdown until two tools can do it.
    assert!(!ui.ai.tools.search_row.is_visible());
    assert!(!ui.ai.tools.read_row.is_visible());
    // Every widget of the section is named for the D16 walk.
    let mut ws = Vec::new();
    all_widgets(ui.ai.tools.root.upcast_ref(), &mut ws);
    for w in ws.iter().filter(|w| w.widget_name().starts_with("agent-")) {
        assert!(
            w.widget_name().starts_with("agent-tools"),
            "{}",
            w.widget_name()
        );
    }
}

/// AI8 decision 9: Install turns the recipe on for this account, the marker
/// exists while AI is on, and the row says it runs.
#[gtk::test]
fn installing_searxng_writes_the_recipe_the_marker_and_starts_it() {
    let ui = tools_ui("tools-install", None);
    open_tools(&ui);
    tools_button(&ui, "agent-tools-install-searxng").emit_clicked();
    settle("the install", || {
        tools_home(&ui)
            .join(".config/gimbal-ai/tools/searxng.on")
            .exists()
    });
    let text = std::fs::read_to_string(tools_apps_dir(&ui).join("apps.json")).unwrap();
    let apps = gm_core::apps::Apps::parse(Some(text.as_str())).unwrap();
    let r = apps.recipe("searxng").expect("searxng joined apps.json");
    assert_eq!(r.users, [glib::user_name().to_string_lossy().to_string()]);
    let installs = std::fs::read_to_string(tools_apps_dir(&ui).join("ai-tools-installs")).unwrap();
    assert!(installs.contains("install-recipe searxng"), "{installs}");
    let calls = std::fs::read_to_string(tools_apps_dir(&ui).join("ai-systemctl")).unwrap();
    assert!(calls.contains("start gimbal-searxng.service"), "{calls}");
    // The row now offers Test and Remove, not Install.
    assert!(!tools_button(&ui, "agent-tools-install-searxng").is_visible());
    assert!(tools_button(&ui, "agent-tools-test-searxng").is_visible());
    assert!(tools_button(&ui, "agent-tools-remove-searxng").is_visible());
    assert!(
        named_row(ui.ai.tools.root.upcast_ref(), "agent-tools-local-searxng")
            .subtitle()
            .unwrap_or_default()
            .contains("Installed")
    );
}

// ------------------------------------------------- AI8c Firecrawl on this computer

/// Answers an alert dialog the way a click does (its detailed signal).
fn alert_respond(d: &adw::AlertDialog, response: &str) {
    d.emit_by_name_with_details::<()>("response", glib::Quark::from_str(response), &[&response]);
    spin();
}

/// The stand-in computer's total memory (`ai-root/proc/meminfo`).
fn set_ram(ui: &Rc<Ui>, gib: u64) {
    let p = tools_apps_dir(ui).join("ai-root/proc");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(
        p.join("meminfo"),
        format!(
            "MemTotal: {} kB\nMemAvailable: 1048576 kB\n",
            gib * 1024 * 1024
        ),
    )
    .unwrap();
    crate::ai_tools::refresh(&ui.ai.tools);
    spin();
}

fn tools_json(ui: &Ui) -> String {
    std::fs::read_to_string(tools_home(ui).join(".config/gimbal-ai/tools.json")).unwrap_or_default()
}

fn firecrawl_subtitle(ui: &Ui) -> String {
    named_row(ui.ai.tools.root.upcast_ref(), "agent-tools-firecrawl-local")
        .subtitle()
        .unwrap_or_default()
        .to_string()
}

/// AI-D21: Firecrawl on this computer is offered at 32 GB and above; below
/// that the row says why, and a Firecrawl elsewhere can still be used.
#[gtk::test]
fn firecrawl_is_offered_at_32_gb_and_explained_below() {
    let ui = tools_ui("tools-fc-ram", None);
    open_tools(&ui);
    set_ram(&ui, 64);
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-install").is_visible());
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-own").is_visible());
    assert!(!tools_button(&ui, "agent-tools-firecrawl-local-test").is_visible());
    assert_eq!(firecrawl_subtitle(&ui), crate::ai_tools::FIRECRAWL_TEXT);
    // A "32 GB" computer reports a little under 32 GiB.
    set_ram(&ui, 31);
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-install").is_visible());
    set_ram(&ui, 16);
    assert!(!tools_button(&ui, "agent-tools-firecrawl-local-install").is_visible());
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-own").is_visible());
    assert_eq!(firecrawl_subtitle(&ui), crate::ai_tools::FIRECRAWL_SMALL);
}

/// AI8c decisions 6 and 9: Install asks first (Docker is set up too when it
/// isn't), then turns the recipe on, points `firecrawl-local` at the gate's
/// socket, makes the marker and starts the unit; Remove stops it, deletes
/// its images and settings, then the recipe.
#[gtk::test]
fn installing_and_removing_firecrawl() {
    let ui = tools_ui("tools-fc-install", None);
    open_tools(&ui);
    set_ram(&ui, 64);
    tools_button(&ui, "agent-tools-firecrawl-local-install").emit_clicked();
    settle("the install question", || {
        ui.ai.tools.dialog.borrow().is_some()
    });
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    assert_eq!(
        d.widget_name(),
        "agent-tools-firecrawl-local-install-dialog"
    );
    assert!(
        d.body().contains("Docker will be set up too"),
        "{}",
        d.body()
    );
    alert_respond(&d, "install");
    let marker = tools_home(&ui).join(".config/gimbal-ai/tools/firecrawl.on");
    settle("the marker", || marker.exists());
    let apps = gm_core::apps::Apps::parse(Some(
        std::fs::read_to_string(tools_apps_dir(&ui).join("apps.json"))
            .unwrap()
            .as_str(),
    ))
    .unwrap();
    assert!(apps.recipe("firecrawl").is_some());
    let installs = std::fs::read_to_string(tools_apps_dir(&ui).join("ai-tools-installs")).unwrap();
    assert!(installs.contains("install-recipe firecrawl"), "{installs}");
    let cfg = gimbal_ai::tools::Tools::load(&tools_home(&ui).join(".config/gimbal-ai/tools.json"));
    let local = cfg.ready("firecrawl-local");
    assert!(local.on);
    let url = local.url.unwrap();
    assert!(
        url.starts_with("unix:") && url.ends_with("gimbal-firecrawl/api.sock"),
        "{url}"
    );
    // Online Firecrawl's entry isn't touched.
    assert!(!cfg.ready("firecrawl").on);
    let calls = std::fs::read_to_string(tools_apps_dir(&ui).join("ai-systemctl")).unwrap();
    assert!(calls.contains("start gimbal-firecrawl.service"), "{calls}");
    assert!(!tools_button(&ui, "agent-tools-firecrawl-local-install").is_visible());
    assert!(!tools_button(&ui, "agent-tools-firecrawl-local-own").is_visible());
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-test").is_visible());
    assert!(
        firecrawl_subtitle(&ui).contains("Installed"),
        "{}",
        firecrawl_subtitle(&ui)
    );
    // With Camofox too, the default page reader offers both, Firecrawl first.
    tools_button(&ui, "agent-tools-install-camofox").emit_clicked();
    settle("camofox", || ui.ai.tools.read_ids.borrow().len() >= 2);
    assert_eq!(
        ui.ai.tools.read_ids.borrow().first().map(String::as_str),
        Some("firecrawl-local")
    );
    // Remove.
    ui.ai.tools.dialog.borrow_mut().take();
    tools_button(&ui, "agent-tools-firecrawl-local-remove").emit_clicked();
    settle("the remove question", || {
        ui.ai.tools.dialog.borrow().is_some()
    });
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    assert_eq!(d.heading().unwrap_or_default(), "Remove Firecrawl?");
    alert_respond(&d, "remove");
    settle("the removal", || {
        !tools_json(&ui).contains("firecrawl-local")
    });
    let docker = std::fs::read_to_string(tools_apps_dir(&ui).join("ai-tools-docker")).unwrap();
    assert!(docker.contains("rmi gimbal-firecrawl/"), "{docker}");
    let calls = std::fs::read_to_string(tools_apps_dir(&ui).join("ai-systemctl")).unwrap();
    assert!(calls.contains("stop gimbal-firecrawl.service"), "{calls}");
    assert!(!marker.exists());
    let apps = gm_core::apps::Apps::parse(Some(
        std::fs::read_to_string(tools_apps_dir(&ui).join("apps.json"))
            .unwrap()
            .as_str(),
    ))
    .unwrap();
    assert!(apps.recipe("firecrawl").is_none());
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-install").is_visible());
}

/// With Docker already set up, Install doesn't say it will be.
#[gtk::test]
fn installing_firecrawl_with_docker_already_set_up() {
    let ui = tools_ui("tools-fc-docker", None);
    let p = tools_apps_dir(&ui).join("apps.json");
    let mut apps =
        gm_core::apps::Apps::parse(std::fs::read_to_string(&p).ok().as_deref()).unwrap_or_default();
    apps.add_recipe_user("docker", "Docker", &glib::user_name().to_string_lossy(), "");
    std::fs::write(&p, apps.to_json()).unwrap();
    open_tools(&ui);
    set_ram(&ui, 64);
    tools_button(&ui, "agent-tools-firecrawl-local-install").emit_clicked();
    settle("the install question", || {
        ui.ai.tools.dialog.borrow().is_some()
    });
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    assert!(!d.body().contains("Docker will be set up"), "{}", d.body());
    alert_respond(&d, "cancel");
    assert!(!tools_json(&ui).contains("firecrawl-local"));
}

/// AI8c decision 8: a Firecrawl elsewhere, by address, with its own key in
/// the keyring (never in tools.json); Test runs; Remove forgets both.
#[gtk::test]
fn using_my_own_firecrawl() {
    let ui = tools_ui("tools-fc-own", None);
    open_tools(&ui);
    set_ram(&ui, 16);
    tools_button(&ui, "agent-tools-firecrawl-local-own").emit_clicked();
    settle("the dialog", || ui.ai.tools.dialog.borrow().is_some());
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    let child = d.extra_child().unwrap();
    let address: adw::EntryRow =
        find_widget(child.upcast_ref(), "agent-tools-firecrawl-own-address")
            .unwrap()
            .downcast()
            .unwrap();
    let key: adw::PasswordEntryRow =
        find_widget(child.upcast_ref(), "agent-tools-firecrawl-own-key")
            .unwrap()
            .downcast()
            .unwrap();
    assert!(!d.is_response_enabled("save"));
    address.set_text("not an address");
    assert!(!d.is_response_enabled("save"));
    address.set_text("http://192.168.1.20:3002/");
    assert!(d.is_response_enabled("save"));
    key.set_text("fc-own-123");
    alert_respond(&d, "save");
    let stored = tools_apps_dir(&ui).join("keyring/firecrawl-local-FIRECRAWL_API_KEY");
    settle("the key", || stored.exists());
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), "fc-own-123");
    let text = tools_json(&ui);
    assert!(text.contains("http://192.168.1.20:3002"), "{text}");
    assert!(!text.contains("fc-own-123"), "the key is in tools.json");
    let tests = std::fs::read_to_string(tools_apps_dir(&ui).join("ai-tools-tests")).unwrap();
    assert!(tests.contains("tools.test firecrawl-local"), "{tests}");
    assert_eq!(
        firecrawl_subtitle(&ui),
        "Your own Firecrawl · http://192.168.1.20:3002"
    );
    assert!(!tools_button(&ui, "agent-tools-firecrawl-local-own").is_visible());
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-remove").is_visible());
    ui.ai.tools.dialog.borrow_mut().take();
    tools_button(&ui, "agent-tools-firecrawl-local-remove").emit_clicked();
    settle("the remove question", || {
        ui.ai.tools.dialog.borrow().is_some()
    });
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    assert_eq!(
        d.heading().unwrap_or_default(),
        "Stop using your own Firecrawl?"
    );
    alert_respond(&d, "remove");
    settle("forgotten", || !stored.exists());
    assert!(!tools_json(&ui).contains("192.168.1.20"));
    assert!(tools_button(&ui, "agent-tools-firecrawl-local-own").is_visible());
    // Nothing of Gimbal's own was touched.
    assert!(!tools_apps_dir(&ui).join("ai-tools-docker").exists());
}

/// AI8 AI-D17: a key is saved in the keyring, never in `tools.json`, and
/// Remove key takes it out again.
#[gtk::test]
fn a_key_is_saved_and_removed() {
    let ui = tools_ui("tools-key", None);
    open_tools(&ui);
    let key: adw::PasswordEntryRow =
        find_widget(ui.ai.tools.root.upcast_ref(), "agent-tools-key-tavily")
            .unwrap()
            .downcast()
            .unwrap();
    key.set_text("tvly-test-123");
    tools_button(&ui, "agent-tools-save-tavily").emit_clicked();
    let stored = tools_apps_dir(&ui).join("keyring/tavily-TAVILY_API_KEY");
    settle("the key", || stored.exists());
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), "tvly-test-123");
    let text = std::fs::read_to_string(tools_home(&ui).join(".config/gimbal-ai/tools.json"))
        .unwrap_or_default();
    assert!(text.contains("\"key\": true"), "{text}");
    assert!(!text.contains("tvly-test-123"), "the key is in tools.json");
    assert!(
        named_expander(ui.ai.tools.root.upcast_ref(), "agent-tools-online-tavily")
            .subtitle()
            .contains("Key saved")
    );
    assert!(key.text().is_empty(), "the field is cleared");
    tools_button(&ui, "agent-tools-remove-key-tavily").emit_clicked();
    settle("the key to go", || !stored.exists());
    assert!(
        named_expander(ui.ai.tools.root.upcast_ref(), "agent-tools-online-tavily")
            .subtitle()
            .contains("No key saved")
    );
}

/// AI8 decision 5: with two tools that can search, the default search tool
/// is offered and its answer is kept; the page reader lists local first.
#[gtk::test]
fn the_default_search_tool_is_offered_and_kept() {
    let ui = tools_ui(
        "tools-defaults",
        Some(
            r#"{"schema":1,"ready":{"searxng":{"on":true},"tavily":{"key":true},"brave":{"key":true},"camofox":{"on":true}},"shared":[],"apps":{}}"#,
        ),
    );
    open_tools(&ui);
    assert!(ui.ai.tools.search_row.is_visible());
    let labels: Vec<String> = ui.ai.tools.search_ids.borrow().clone();
    assert_eq!(labels, ["searxng", "tavily", "brave"]);
    assert_eq!(ui.ai.tools.search_row.selected(), 0);
    // Picking Brave is kept in tools.json.
    ui.ai.tools.search_row.set_selected(2);
    spin();
    let text = std::fs::read_to_string(tools_home(&ui).join(".config/gimbal-ai/tools.json"))
        .unwrap_or_default();
    assert!(text.contains("\"default_search\": \"brave\""), "{text}");
    // The page reader: Camofox first (it's the only one set up).
    if ui.ai.tools.read_row.is_visible() {
        assert_eq!(ui.ai.tools.read_ids.borrow().first().unwrap(), "camofox");
    }
}

/// AI8 decision 11: a server another app registered is listed with where it
/// came from and what it runs, and sharing asks first.
#[gtk::test]
fn found_servers_are_listed_and_sharing_asks() {
    let ui = tools_ui("tools-found", None);
    let home = tools_home(&ui);
    std::fs::write(
        home.join(".claude.json"),
        r#"{"mcpServers":{"art":{"command":"/bin/art","args":["--stdio"],"env":{"ART_TOKEN":"sekret"}}}}"#,
    )
    .unwrap();
    open_tools(&ui);
    settle("the found servers", || {
        !ui.ai.tools.found.borrow().is_empty()
    });
    let found = ui.ai.tools.found.borrow().clone();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].app, "claude-code");
    assert_eq!(found[0].env_keys, ["ART_TOKEN"]);
    let row = named_row(
        ui.ai.tools.root.upcast_ref(),
        "agent-tools-found-claude-code-art",
    );
    assert!(row.title().contains("Claude Code"), "{}", row.title());
    let subtitle = row.subtitle().unwrap_or_default();
    assert!(subtitle.contains("/bin/art --stdio"), "{subtitle}");
    assert!(subtitle.contains("ART_TOKEN"), "{subtitle}");
    tools_button(&ui, "agent-tools-share-art").emit_clicked();
    let d = ui
        .ai
        .tools
        .dialog
        .borrow()
        .clone()
        .expect("the share dialog");
    let body = d.body();
    assert!(body.contains("/bin/art --stdio"), "{body}");
    assert!(body.contains("ART_TOKEN"), "{body}");
    assert!(body.contains("keyring"), "{body}");
    // Cancel shares nothing.
    d.force_close();
    let text =
        std::fs::read_to_string(home.join(".config/gimbal-ai/tools.json")).unwrap_or_default();
    assert!(!text.contains("\"art\""), "{text}");
}

/// AI8b: search the Registry, More, a plan with a setting and a secret, Add
/// with progress, Test after it, and the new row.
#[gtk::test]
fn adding_a_tool_searches_the_registry_and_adds_it() {
    use gimbal_ai::tools::plan::{PlanSetting, ToolPlan};
    let (ui, _, dir) = window_with_apps_then("tools-add", "no-device\n", |dir| {
        let home = dir.join("ai-home");
        std::fs::create_dir_all(home.join(".config/gimbal-ai")).unwrap();
        std::fs::write(dir.join("agents.json"), r#"{"enabled": true}"#).unwrap();
    });
    let fake = fake_director(&dir);
    let plan = ToolPlan {
        id: "time".into(),
        title: "Time".into(),
        description: "A live clock.".into(),
        version: "1.0.0".into(),
        kind: "program".into(),
        package: String::new(),
        source: "registry".into(),
        registry_name: "io.github.example/time".into(),
        publisher: "io.github.example".into(),
        vouches: "The registry checked that the name `io.github.example/time` belongs to that GitHub account. It doesn't check what the tool does.".into(),
        repository: Some("https://example.com/time".into()),
        command: "/opt/time --stdio".into(),
        program: "/opt/time".into(),
        args: vec!["--stdio".into()],
        settings: vec![
            PlanSetting {
                name: "TZ".into(),
                description: "Time zone".into(),
                default: Some("UTC".into()),
                target: "arg".into(),
                ..Default::default()
            },
            PlanSetting {
                name: "API_KEY".into(),
                description: "API key".into(),
                required: true,
                secret: true,
                secret_guessed: true,
                target: "env".into(),
                target_name: "API_KEY".into(),
                ..Default::default()
            },
        ],
        sandbox: true,
        ..Default::default()
    };
    fake.set(
        "registry_pages",
        serde_json::json!({
            "": {"entries": [{"name":"io.github.example/time","title":"Time","description":"A live clock.","publisher":"io.github.example","version":"1.0.0","how":"Runs on this computer"}], "next_cursor": "c1"},
            "c1": {"entries": [{"name":"io.github.example/other","title":"Other","description":"Another tool.","publisher":"io.github.example","version":"2.0.0","how":"Online"}], "next_cursor": null}
        }),
    );
    fake.set(
        "plans",
        serde_json::json!({"registry:io.github.example/time": plan}),
    );
    open_tools(&ui);
    tools_button(&ui, "agent-tools-add").emit_clicked();
    settle("the add dialog", || ui.ai.tools.dialog.borrow().is_some());
    let search = find_widget(ui.ai.tools.root.upcast_ref(), "never");
    assert!(search.is_none());
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    let child = d.extra_child().unwrap();
    let search = find_widget(child.upcast_ref(), "agent-tools-add-search")
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap();
    search.set_text("time");
    find_widget(child.upcast_ref(), "agent-tools-add-search-go")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    settle("the first result", || {
        find_widget(child.upcast_ref(), "agent-tools-add-result-0").is_some()
    });
    // More brings the second page.
    find_widget(child.upcast_ref(), "agent-tools-add-more")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    settle("the second page", || {
        find_widget(child.upcast_ref(), "agent-tools-add-result-1").is_some()
    });
    find_widget(child.upcast_ref(), "agent-tools-add-choose-0")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    settle("the plan", || ui.ai.tools.add_plan.borrow().is_some());
    let plan_d = ui.ai.tools.dialog.borrow().clone().unwrap();
    let plan_child = plan_d.extra_child().unwrap();
    let cmd = find_widget(plan_child.upcast_ref(), "agent-tools-plan-command")
        .unwrap()
        .downcast::<gtk::Label>()
        .unwrap();
    assert_eq!(cmd.label(), "/opt/time --stdio");
    let text: Vec<String> = {
        let mut ws = Vec::new();
        all_widgets(plan_child.upcast_ref(), &mut ws);
        ws.iter()
            .filter_map(|w| w.downcast_ref::<gtk::Label>())
            .map(|l| l.label().to_string())
            .collect()
    };
    assert!(
        text.iter()
            .any(|t| t.contains("doesn't check what the tool does")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.contains("The sandbox keeps this tool away from your files and keys")),
        "{text:?}"
    );
    let secret = find_widget(plan_child.upcast_ref(), "agent-tools-add-setting-API_KEY")
        .unwrap()
        .downcast::<adw::PasswordEntryRow>()
        .unwrap();
    secret.set_text("sekrit-123");
    let tz = find_widget(plan_child.upcast_ref(), "agent-tools-add-setting-TZ")
        .unwrap()
        .downcast::<adw::EntryRow>()
        .unwrap();
    tz.set_text("UTC");
    plan_d.emit_by_name::<()>("response", &[&"add"]);
    settle("the added row", || {
        find_widget(ui.ai.tools.root.upcast_ref(), "agent-tools-added-time").is_some()
    });
    let key = tools_apps_dir(&ui).join("keyring/time-API_KEY");
    assert_eq!(std::fs::read_to_string(&key).unwrap(), "sekrit-123");
    let p = tools_home(&ui).join(".config/gimbal-ai/tools.json");
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(text.contains("\"id\": \"time\""), "{text}");
    assert!(!text.contains("sekrit-123"), "a secret reached tools.json");
    // The progress dialog showed the Test's answer.
    settle("the test's answer", || {
        let d = ui.ai.tools.dialog.borrow().clone();
        let Some(d) = d else { return false };
        let Some(child) = d.extra_child() else {
            return false;
        };
        find_widget(child.upcast_ref(), "agent-tools-add-progress")
            .and_then(|w| w.downcast::<gtk::Label>().ok())
            .is_some_and(|l| l.label().contains("Time offers 2 tools"))
    });
    let row = named_row(ui.ai.tools.root.upcast_ref(), "agent-tools-added-time");
    assert!(
        row.subtitle()
            .unwrap_or_default()
            .contains("In the sandbox")
    );
}

/// AI8b: Paste with kinds and an unreadable one; filepath settings get a
/// folder chooser; blocked plans can't be added.
#[gtk::test]
fn pasting_opens_plans_and_unreadable_text_says_so() {
    use gimbal_ai::tools::plan::{PlanSetting, ToolPlan};
    let (ui, _, dir) = window_with_apps_then("tools-paste", "no-device\n", |dir| {
        let home = dir.join("ai-home");
        std::fs::create_dir_all(home.join(".config/gimbal-ai")).unwrap();
        std::fs::write(dir.join("agents.json"), r#"{"enabled": true}"#).unwrap();
    });
    let fake = fake_director(&dir);
    let npm = ToolPlan {
        id: "pkg".into(),
        title: "Pkg".into(),
        description: "Pasted command".into(),
        version: "1.2.3".into(),
        kind: "npm".into(),
        package: "pkg".into(),
        source: "pasted".into(),
        command: "node node_modules/pkg/bin.js".into(),
        program: "node".into(),
        args: vec!["node_modules/pkg/bin.js".into()],
        sandbox: true,
        ..Default::default()
    };
    let url = ToolPlan {
        id: "example".into(),
        title: "Example".into(),
        description: "Pasted address".into(),
        version: "online".into(),
        kind: "url".into(),
        source: "pasted".into(),
        command: "https://example.com/mcp".into(),
        url: Some("https://example.com/mcp".into()),
        ..Default::default()
    };
    let file = ToolPlan {
        id: "files".into(),
        title: "Files".into(),
        description: "Filesystem".into(),
        version: "1.0.0".into(),
        kind: "npm".into(),
        package: "@modelcontextprotocol/server-filesystem".into(),
        source: "pasted".into(),
        command: "node files.js".into(),
        program: "node".into(),
        args: vec!["files.js".into(), "{allowed_directory}".into()],
        settings: vec![PlanSetting {
            name: "allowed_directory".into(),
            description: "Folder".into(),
            required: true,
            file_path: true,
            target: "arg".into(),
            ..Default::default()
        }],
        sandbox: true,
        ..Default::default()
    };
    let blocked = ToolPlan {
        id: "pasted".into(),
        title: "Pasted tool".into(),
        description: "Pasted text".into(),
        version: "local".into(),
        kind: "program".into(),
        source: "pasted".into(),
        blocked: Some("Gimbal can't tell what this runs. What it could read: do the thing".into()),
        blocked_code: Some("unreadable".into()),
        ..Default::default()
    };
    fake.set(
        "plans",
        serde_json::json!({
            "pasted:npx -y pkg@1.2.3": npm,
            "pasted:https://example.com/mcp": url,
            "pasted:files": file,
            "pasted:do the thing": blocked,
        }),
    );
    open_tools(&ui);
    for (text, kind, blocked_plan) in [
        ("npx -y pkg@1.2.3", "npm", false),
        ("https://example.com/mcp", "url", false),
        ("files", "npm", false),
        ("do the thing", "program", true),
    ] {
        tools_button(&ui, "agent-tools-add").emit_clicked();
        settle("the add dialog", || ui.ai.tools.dialog.borrow().is_some());
        let d = ui.ai.tools.dialog.borrow().clone().unwrap();
        let child = d.extra_child().unwrap();
        let paste = find_widget(child.upcast_ref(), "agent-tools-add-paste")
            .unwrap()
            .downcast::<gtk::Entry>()
            .unwrap();
        paste.set_text(text);
        find_widget(child.upcast_ref(), "agent-tools-add-continue")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        settle("the plan", || {
            ui.ai
                .tools
                .add_plan
                .borrow()
                .as_ref()
                .is_some_and(|p| p.source == "pasted")
        });
        let plan = ui.ai.tools.add_plan.borrow().clone().unwrap();
        assert_eq!(plan.kind, kind, "{text}");
        let plan_d = ui.ai.tools.dialog.borrow().clone().unwrap();
        let plan_child = plan_d.extra_child().unwrap();
        if blocked_plan {
            assert!(find_widget(plan_child.upcast_ref(), "agent-tools-plan-blocked").is_some());
            assert!(
                find_widget(plan_child.upcast_ref(), "agent-tools-plan-blocked")
                    .unwrap()
                    .downcast::<gtk::Label>()
                    .unwrap()
                    .label()
                    .contains("Gimbal can't tell what this runs")
            );
        }
        if text == "files" {
            assert!(
                find_widget(
                    plan_child.upcast_ref(),
                    "agent-tools-add-folder-allowed_directory"
                )
                .is_some()
            );
        }
        plan_d.force_close();
        ui.ai.tools.dialog.borrow_mut().take();
        ui.ai.tools.add_plan.borrow_mut().take();
        spin();
    }
}

/// AI8b r1 F5: the live setting note is lookup-free, uses the setting's
/// own name/description, and never shows for ordinary values like UTC.
#[gtk::test]
fn typing_into_a_setting_shows_exact_local_notes_without_a_lookup() {
    use gimbal_ai::tools::plan::{PlanSetting, ToolPlan};
    let (ui, _, dir) = window_with_apps_then("tools-local-note", "no-device\n", |dir| {
        let home = dir.join("ai-home");
        std::fs::create_dir_all(home.join(".config/gimbal-ai")).unwrap();
        std::fs::write(dir.join("agents.json"), r#"{"enabled": true}"#).unwrap();
    });
    let fake = fake_director(&dir);
    let plan = ToolPlan {
        id: "local".into(),
        title: "Local".into(),
        description: "Test".into(),
        version: "1.0.0".into(),
        kind: "program".into(),
        source: "pasted".into(),
        command: "/opt/local".into(),
        program: "/opt/local".into(),
        settings: vec![
            PlanSetting {
                name: "TZ".into(),
                description: "Time zone".into(),
                default: Some("UTC".into()),
                target: "env".into(),
                target_name: "TZ".into(),
                ..Default::default()
            },
            PlanSetting {
                name: "HA_URL".into(),
                description: "Home Assistant address".into(),
                target: "env".into(),
                target_name: "HA_URL".into(),
                ..Default::default()
            },
            PlanSetting {
                name: "API_URL".into(),
                description: "Server address".into(),
                secret: true,
                target: "env".into(),
                target_name: "API_URL".into(),
                ..Default::default()
            },
        ],
        sandbox: true,
        ..Default::default()
    };
    fake.set("plans", serde_json::json!({"pasted:/opt/local": plan}));
    open_tools(&ui);
    tools_button(&ui, "agent-tools-add").emit_clicked();
    settle("the add dialog", || ui.ai.tools.dialog.borrow().is_some());
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    let child = d.extra_child().unwrap();
    let paste = find_widget(child.upcast_ref(), "agent-tools-add-paste")
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap();
    paste.set_text("/opt/local");
    find_widget(child.upcast_ref(), "agent-tools-add-continue")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    settle("the plan", || ui.ai.tools.add_plan.borrow().is_some());
    let plan_d = ui.ai.tools.dialog.borrow().clone().unwrap();
    let plan_child = plan_d.extra_child().unwrap();
    let note = |name: &str| -> String {
        find_widget(
            plan_child.upcast_ref(),
            &format!("agent-tools-add-note-{name}"),
        )
        .unwrap()
        .downcast::<gtk::Label>()
        .unwrap()
        .label()
        .to_string()
    };
    assert_eq!(note("TZ"), "", "UTC is not a local address");
    assert_eq!(note("HA_URL"), "");
    assert_eq!(note("API_URL"), "");
    let tz = find_widget(plan_child.upcast_ref(), "agent-tools-add-setting-TZ")
        .unwrap()
        .downcast::<adw::EntryRow>()
        .unwrap();
    tz.set_text("8080");
    assert_eq!(note("TZ"), "");
    tz.set_text("homeassistant");
    assert_eq!(note("TZ"), "", "a dotless name in TZ isn't an address");
    let ha = find_widget(plan_child.upcast_ref(), "agent-tools-add-setting-HA_URL")
        .unwrap()
        .downcast::<adw::EntryRow>()
        .unwrap();
    ha.set_text("homeassistant");
    assert!(note("HA_URL").contains("This points at your home network"));
    ha.set_text("192.168.1.5");
    assert!(note("HA_URL").contains("This points at your home network"));
    ha.set_text("config.yaml");
    assert_eq!(note("HA_URL"), "");
    // A secret setting is never checked.
    let api = find_widget(plan_child.upcast_ref(), "agent-tools-add-setting-API_URL")
        .unwrap()
        .downcast::<adw::PasswordEntryRow>()
        .unwrap();
    api.set_text("http://192.168.1.5");
    assert_eq!(note("API_URL"), "");
    // Typing many dotted values must not block on DNS lookups.
    let start = std::time::Instant::now();
    for i in 0..50 {
        ha.set_text(&format!("host{i}.example.invalid"));
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(250),
        "typing blocked for {elapsed:?} — a lookup ran in Gimbal Manager"
    );
    plan_d.force_close();
}

/// AI8b: Settings and access… (settings, grants, Run without the sandbox),
/// Check for a newer version, and Remove's dialog.
#[gtk::test]
fn an_added_tools_settings_check_and_remove() {
    use gimbal_ai::tools::{Added, Grants, Tools};
    let (ui, _, dir) = window_with_apps_then("tools-added", "no-device\n", |dir| {
        let home = dir.join("ai-home");
        std::fs::create_dir_all(home.join(".config/gimbal-ai")).unwrap();
        std::fs::write(dir.join("agents.json"), r#"{"enabled": true}"#).unwrap();
    });
    let fake = fake_director(&dir);
    let dirs = gimbal_ai::Dirs::under(&dir.join("ai-home"));
    let mut cfg = Tools::default();
    cfg.added.push(Added {
        id: "time".into(),
        title: "Time".into(),
        source: "pasted".into(),
        version: "1.0.0".into(),
        kind: "program".into(),
        package: String::new(),
        command: "/opt/time".into(),
        args: vec!["--stdio".into()],
        env_keys: vec!["API_KEY".into()],
        grants: Grants::default(),
        ..Default::default()
    });
    cfg.save(&dirs.tools()).unwrap();
    let key = dir.join("keyring/time-API_KEY");
    std::fs::create_dir_all(key.parent().unwrap()).unwrap();
    std::fs::write(&key, "sekrit").unwrap();
    fake.set(
        "tools_state",
        serde_json::json!({"tools": [{
            "id": "time", "title": "Time", "added": true, "set_up": true,
            "version": "1.0.0", "kind": "program", "source": "pasted",
            "command": "/opt/time", "args": ["--stdio"], "env_keys": ["API_KEY"],
            "pin": "1.0.0:abcd", "sandboxed": true,
            "settings": [{"name": "TZ", "description": "", "required": false,
                          "secret": false, "secret_guessed": false, "default": "UTC",
                          "target": "arg", "target_name": ""}],
            "values": {"TZ": "UTC"}
        }], "address": "http://127.0.0.1:13300/mcp", "local_pages": false}),
    );
    open_tools(&ui);
    settle("the added row", || {
        find_widget(ui.ai.tools.root.upcast_ref(), "agent-tools-added-time").is_some()
    });
    let row = named_row(ui.ai.tools.root.upcast_ref(), "agent-tools-added-time");
    assert!(
        row.subtitle()
            .unwrap_or_default()
            .contains("In the sandbox")
    );
    tools_button(&ui, "agent-tools-added-settings-time").emit_clicked();
    settle("the settings dialog", || {
        find_widget(ui.ai.tools.root.upcast_ref(), "never").is_none()
    });
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    let child = d.extra_child().unwrap();
    assert!(find_widget(child.upcast_ref(), "agent-tools-settings-unsandboxed").is_some());
    let text: Vec<String> = {
        let mut ws = Vec::new();
        all_widgets(child.upcast_ref(), &mut ws);
        ws.iter()
            .filter_map(|w| w.downcast_ref::<gtk::Label>())
            .map(|l| l.label().to_string())
            .collect()
    };
    assert!(
        text.iter().any(|t| t.contains(
            "Without the sandbox, this tool can read and change everything your account can"
        )),
        "{text:?}"
    );
    let sw = find_widget(child.upcast_ref(), "agent-tools-settings-unsandboxed")
        .unwrap()
        .downcast::<gtk::Switch>()
        .unwrap();
    sw.set_active(true);
    let ai_tools = dir.join("ai-tools.json");
    assert!(
        std::fs::read_to_string(&ai_tools)
            .unwrap()
            .contains("\"id\":\"time\"")
    );
    d.emit_by_name::<()>("response", &[&"save"]);
    settle("the change call", || {
        fake.calls().iter().any(|c| c.starts_with("tools.change"))
    });
    assert!(
        fake.calls()
            .iter()
            .any(|c| c.contains("tools.change") && c.contains("TZ"))
    );
    // Check for a newer version: newest first.
    tools_button(&ui, "agent-tools-added-check-time").emit_clicked();
    settle("the check", || {
        ui.ai.tools.last_note.borrow().contains("newest")
    });
    let note = ui.ai.tools.last_note.borrow().clone();
    assert!(note.contains("newest"), "{note}");
    // Remove's dialog says exactly what goes.
    tools_button(&ui, "agent-tools-added-remove-time").emit_clicked();
    settle("the remove dialog", || {
        ui.ai.tools.dialog.borrow().is_some()
    });
    let d = ui.ai.tools.dialog.borrow().clone().unwrap();
    assert_eq!(d.heading().unwrap(), "Remove Time?");
    assert_eq!(
        d.body(),
        "Deletes Time, its folder and its saved keys. Its own files in that folder go too."
    );
    d.emit_by_name::<()>("response", &[&"remove"]);
    settle("the row to go", || {
        find_widget(ui.ai.tools.root.upcast_ref(), "agent-tools-added-time").is_none()
    });
    assert!(!key.exists(), "the saved key is deleted too");
}

/// AI2 T2–T4: the fixture's models, one row each, and all six engines.
#[gtk::test]
fn local_ai_lists_every_model_and_engine() {
    let ui = local_ui();
    open_local(&ui);
    let names: Vec<String> = ui
        .ai
        .local
        .model_rows
        .borrow()
        .iter()
        .map(|(m, _)| m.name.clone())
        .collect();
    assert_eq!(names, ["Gemma 4 E4B", "Old Model", "Qwen4-35B-A3B"]);
    let gemma = model_row(&ui, "Gemma 4 E4B");
    let line = gemma.subtitle().to_string();
    assert!(line.starts_with("4-bit, "), "{line}");
    assert!(
        line.contains("llama.cpp") && line.contains("up to 128K context"),
        "{line}"
    );
    assert!(!line.contains("GGUF"), "no format in the main line: {line}");
    let maya = model_row(&ui, "Qwen4-35B-A3B");
    let line = maya.subtitle().to_string();
    assert!(line.starts_with("4-bit, 31 GB"), "{line}");
    assert!(
        line.contains("Project Maya") && line.contains("1M context"),
        "{line}"
    );
    // The drive that isn't connected: greyed, and it can't be opened.
    let old = model_row(&ui, "Old Model");
    assert!(!old.is_sensitive());
    assert!(old.subtitle().contains("on a drive that isn't connected"));
    // Maya's existing folder joined the models folders once (AI-D12).
    let s = gimbal_ai::Settings::load(&ui.ai.local.backend.dirs().settings());
    assert!(s.maya_folder_added);
    assert!(s.folders.iter().any(|f| f.path.ends_with("Maya-models")));
    use gimbal_ai::EngineId as E;
    // AI8e F6: no Library entry here, so each says it came from outside.
    for (e, start) in [
        (
            E::Maya,
            "Version 1.2.11 · Not running · 1 model · Updates with Gimbal OS · ",
        ),
        (
            E::LlamaCpp,
            "Version 7001 · Not running · 1 model · Updates with Gimbal OS · ",
        ),
    ] {
        let line = engine_subtitle(&ui, e);
        assert!(
            line.starts_with(start) && line.ends_with(": remove it the way it was installed"),
            "{line}"
        );
    }
    assert_eq!(engine_subtitle(&ui, E::Ollama), "Not installed");
    assert_eq!(
        engine_subtitle(&ui, E::LmStudio),
        "Not installed · Not open source"
    );
    assert!(
        engine_subtitle(&ui, E::Vllm)
            .starts_with("Not installed. vLLM needs an NVIDIA graphics card")
    );
    let installs: Vec<String> = {
        let mut ws = Vec::new();
        all_widgets(ui.ai.local.engines_list.upcast_ref(), &mut ws);
        ws.iter()
            .map(|w| w.widget_name().to_string())
            .filter(|n| n.starts_with("agent-local-install-"))
            .collect()
    };
    assert_eq!(
        installs,
        [
            "agent-local-install-strata",
            "agent-local-install-ollama",
            "agent-local-install-lm-studio"
        ]
    );
}

/// AI-D9: the dialog names the files, the drive and the size; Delete
/// deletes exactly them. The person's other file and the folder stay.
#[gtk::test]
fn remove_deletes_exactly_what_its_dialog_lists() {
    let ui = local_ui();
    open_local(&ui);
    let m = ui
        .ai
        .local
        .model_rows
        .borrow()
        .iter()
        .find(|(m, _)| m.name == "Gemma 4 E4B")
        .unwrap()
        .0
        .clone();
    crate::local_ai_page::ask_remove(&ui.ai.local, &m);
    settle("the dialog", || {
        ui.ai.local.remove_dialog.borrow().is_some()
    });
    let (d, plan) = ui.ai.local.remove_dialog.borrow().clone().unwrap();
    assert_eq!(d.heading().unwrap(), "Delete Gemma 4 E4B?");
    assert!(
        d.body().starts_with("2 files and folders, "),
        "{}",
        d.body()
    );
    assert_eq!(d.default_response().as_deref(), Some("cancel"));
    assert_eq!(
        d.response_appearance("delete"),
        adw::ResponseAppearance::Destructive
    );
    let mut ws = Vec::new();
    all_widgets(d.extra_child().unwrap().upcast_ref(), &mut ws);
    let text: Vec<String> = ws
        .iter()
        .filter_map(|w| w.downcast_ref::<gtk::Label>())
        .map(|l| l.label().to_string())
        .collect();
    assert!(text.contains(&"These 2 go:".to_string()), "{text:?}");
    assert!(
        text.iter()
            .any(|t| t.contains("Gemma-4-E4B-it-Q4_K_M.gguf"))
    );
    assert!(text.contains(&"This deletes them for good. It can't be undone.".to_string()));
    assert!(
        !text.iter().any(|t| t.contains("snapshots")),
        "no snapshots here"
    );
    assert_eq!(plan.items.len(), 2);
    let models = ui.ai.local.backend.dirs().home.join("Models");
    d.emit_by_name::<()>("response", &[&"delete"]);
    settle("the delete", || !ui.ai.local.last_note.borrow().is_empty());
    local_done(&ui);
    assert!(!models.join("Gemma-4-E4B-it-Q4_K_M.gguf").exists());
    assert!(!models.join("mmproj-Gemma-4-E4B-F16.gguf").exists());
    assert!(models.join("notes.txt").exists() && models.is_dir());
    assert!(
        ui.ai
            .local
            .last_note
            .borrow()
            .starts_with("Gemma 4 E4B is deleted")
    );
    let log = std::fs::read_to_string(ui.ai.local.backend.dirs().log()).unwrap();
    assert_eq!(log.lines().count(), 2, "{log}");
    assert!(
        !ui.ai
            .local
            .model_rows
            .borrow()
            .iter()
            .any(|(m, _)| m.name == "Gemma 4 E4B")
    );
}

/// Maya's own plan in the dialog: its folder, what stays and why. Cancel
/// deletes nothing.
#[gtk::test]
fn removing_a_maya_model_shows_mayas_own_plan() {
    let ui = local_ui();
    open_local(&ui);
    let m = ui
        .ai
        .local
        .model_rows
        .borrow()
        .iter()
        .find(|(m, _)| m.name == "Qwen4-35B-A3B")
        .unwrap()
        .0
        .clone();
    crate::local_ai_page::ask_remove(&ui.ai.local, &m);
    settle("the dialog", || {
        ui.ai.local.remove_dialog.borrow().is_some()
    });
    let (d, plan) = ui.ai.local.remove_dialog.borrow().clone().unwrap();
    assert_eq!(
        d.heading().unwrap(),
        "Delete Qwen4-35B-A3B and everything downloaded with it?"
    );
    assert!(
        d.body().starts_with("1 file or folder, 31 GB"),
        "{}",
        d.body()
    );
    assert_eq!(
        plan.keeps,
        ["/m/dflash2/d.pack stays: Maya's maya-other uses it too."]
    );
    d.emit_by_name::<()>("response", &[&"cancel"]);
    spin();
    let calls = std::fs::read_to_string(
        ui.ai
            .local
            .backend
            .fake
            .as_ref()
            .unwrap()
            .join("ai-rec/calls"),
    )
    .unwrap();
    assert!(calls.contains("run gimbal-maya delete-plan maya-qwen4-fitq-4.0bpw"));
    assert!(!calls.contains("run gimbal-maya delete maya"), "{calls}");
    assert!(
        ui.ai
            .local
            .backend
            .dirs()
            .home
            .join("Maya-models/Qwen4-35B-A3B")
            .is_dir()
    );
}

/// Add a folder… adds its models; Stop looking here takes them away again
/// and leaves the files.
#[gtk::test]
fn add_a_folder_adds_rows_and_stop_looking_takes_them_away() {
    use gimbal_ai::gguf::test_file;
    let ui = local_ui();
    open_local(&ui);
    let extra = ui.ai.local.backend.dirs().home.join("More");
    std::fs::create_dir_all(&extra).unwrap();
    std::fs::write(
        extra.join("Phi-5-mini-Q8_0.gguf"),
        test_file::model("Phi 5 mini", "phi3", 7, 16384, 10),
    )
    .unwrap();
    crate::local_ai_page::add_folder(&ui.ai.local, &extra);
    local_done(&ui);
    let row = model_row(&ui, "Phi 5 mini");
    assert!(row.subtitle().starts_with("8-bit"));
    let s = gimbal_ai::Settings::load(&ui.ai.local.backend.dirs().settings());
    assert!(s.folders.iter().any(|f| f.path == extra && f.by_hand));
    crate::local_ai_page::stop_looking(&ui.ai.local, &extra);
    local_done(&ui);
    assert!(
        !ui.ai
            .local
            .model_rows
            .borrow()
            .iter()
            .any(|(m, _)| m.name == "Phi 5 mini")
    );
    assert!(extra.join("Phi-5-mini-Q8_0.gguf").exists());
}

/// T7: "models" finds Local AI by its name, opening the AI tab on it, only
/// while AI is on.
#[gtk::test]
fn searching_for_models_opens_local_ai() {
    let ui = local_ui();
    search_for(&ui, "models");
    assert_eq!(result_titles(&ui), ["Local AI"]);
    ui.search.emit_activate();
    local_done(&ui);
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("ai"));
    assert_eq!(ui.ai.content.visible_child_name().as_deref(), Some("local"));
    // AI off: no Local AI in the search.
    ui.ai.agents.enabled.set_active(false);
    ui.tabs.set_visible_child_name("settings");
    search_for(&ui, "models");
    assert!(result_titles(&ui).is_empty());
}

/// AI-D2 + D16: with AI off, the AI tab has no sidebar, Local AI can't be
/// opened, and no scan runs (nothing reads an engine's store or calls an
/// engine).
#[gtk::test]
fn with_ai_off_there_is_no_sidebar_and_no_scan() {
    let (ui, _, dir) = window_with_apps_then("local-ai-off", "no-device\n", |dir| {
        local_ai_fixture(dir);
        std::fs::write(dir.join("agents.json"), r#"{"enabled": false}"#).unwrap();
    });
    crate::window::show_ai(&ui);
    crate::ai_tab::show_local(&ui.ai);
    ui.ai.sidebar.select_row(Some(&ui.ai.local_row));
    spin();
    assert!(!ui.ai.split.shows_sidebar());
    assert_eq!(
        ui.ai.content.visible_child_name().as_deref(),
        Some("assistant")
    );
    crate::local_ai_page::scan(&ui.ai.local);
    spin();
    assert_eq!(ui.ai.local.scans.get(), 0);
    assert!(!dir.join("ai-rec/calls").exists(), "no engine was asked");
    // On, then off again: the sidebar comes and goes.
    ui.ai.agents.enabled.set_active(true);
    assert!(ui.ai.split.shows_sidebar());
    ui.ai.agents.enabled.set_active(false);
    assert!(!ui.ai.split.shows_sidebar());
    assert_eq!(
        ui.ai.content.visible_child_name().as_deref(),
        Some("assistant")
    );
}

// ------------------------------------------------------------- AI4 the director

/// A stand-in director on a scratch socket: canned `status` and `models`,
/// every call recorded, and a first `load` that doesn't fit.
struct FakeDirector {
    sock: PathBuf,
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    connects: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    state: std::sync::Arc<std::sync::Mutex<serde_json::Value>>,
    memory_first: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl FakeDirector {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn set(&self, key: &str, v: serde_json::Value) {
        self.state.lock().unwrap()[key] = v;
    }
    fn status(&self, key: &str, v: serde_json::Value) {
        self.state.lock().unwrap()["status"][key] = v;
    }
    /// Gone: Local AI isn't running.
    fn stop(&self) {
        let _ = std::fs::remove_file(&self.sock);
    }
}

impl Drop for FakeDirector {
    fn drop(&mut self) {
        self.stop();
    }
}

fn fake_director(dir: &std::path::Path) -> FakeDirector {
    use std::io::{BufRead, Write};
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let sock = PathBuf::from(format!("/tmp/gmai-{}-{unique}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    std::fs::write(dir.join("ai-socket"), sock.display().to_string()).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = FakeDirector {
        sock,
        calls: Default::default(),
        connects: Default::default(),
        state: std::sync::Arc::new(std::sync::Mutex::new(serde_json::json!({
            "status": {
                "version": "0.52.0", "address": "http://127.0.0.1:13300/v1",
                "loaded": [], "loading": null, "queue": [], "last_swap": null, "engines": [],
                "memory": { "ram_free_mib": 118784, "reserve_mib": 3584, "cards": [
                    { "name": "card1", "pci": "0000:03:00.0", "total_mib": 20464, "free_mib": 17408, "display": true },
                    { "name": "card0", "pci": "0000:11:00.0", "total_mib": 20464, "free_mib": 18432, "display": false }
                ] },
                "settings": { "schema": 2, "reserve_mib": 3584 }
            },
            "models": [],
            "tailnet": {"on": false, "address": null, "key": false, "problem": null, "found_tools": true},
            "tools_state": {"tools": [], "address": "http://127.0.0.1:13300/mcp",
                            "local_pages": false, "default_search": null, "default_read": null},
            "registry_pages": {},
            "plans": {},
            "update_check": {"newest": true, "message": "This is the newest version."},
            "recommend": null,
            "downloads": [],
            "hf_repos": {},
            "download_error": null
        }))),
        memory_first: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
    };
    let (calls, connects, state, memory_first) = (
        f.calls.clone(),
        f.connects.clone(),
        f.state.clone(),
        f.memory_first.clone(),
    );
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        fn broadcast(
            subs: &std::sync::Arc<std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>>,
            v: &serde_json::Value,
        ) {
            let line = format!("{v}\n");
            let mut list = subs.lock().unwrap();
            let mut keep = Vec::new();
            for mut s in list.drain(..) {
                if s.write_all(line.as_bytes()).is_ok() {
                    keep.push(s);
                }
            }
            *list = keep;
        }
        fn title_of(dir: &std::path::Path, id: &str) -> String {
            let p = dir.join("ai-home/.config/gimbal-ai/tools.json");
            let cfg = gimbal_ai::tools::Tools::load(&p);
            cfg.added_named(id)
                .map(|a| a.title.clone())
                .unwrap_or_else(|| id.to_string())
        }
        for s in listener.incoming().flatten() {
            connects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let (calls, state, memory_first, events, dir) = (
                calls.clone(),
                state.clone(),
                memory_first.clone(),
                events.clone(),
                dir.clone(),
            );
            std::thread::spawn(move || {
                let ev_stream = s.try_clone().unwrap();
                let mut w = s.try_clone().unwrap();
                let r = std::io::BufReader::new(s);
                for line in r.lines() {
                    let Ok(line) = line else { return };
                    let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
                    let (id, method) = (
                        v["id"].clone(),
                        v["method"].as_str().unwrap_or("").to_string(),
                    );
                    let params = v["params"].clone();
                    if method == "events" {
                        events.lock().unwrap().push(ev_stream.try_clone().unwrap());
                        let answer = serde_json::json!({ "id": id, "ok": true, "result": { "events": true } });
                        if w.write_all(format!("{answer}\n").as_bytes()).is_err() {
                            return;
                        }
                        continue;
                    }
                    if method != "status" && method != "models" && method != "calibration" {
                        calls.lock().unwrap().push(format!("{method} {params}"));
                    }
                    let st = state.lock().unwrap().clone();
                    let answer = match method.as_str() {
                        "status" => {
                            serde_json::json!({ "id": id, "ok": true, "result": st["status"] })
                        }
                        "models" => {
                            serde_json::json!({ "id": id, "ok": true, "result": st["models"] })
                        }
                        "calibration" => {
                            match st["calibs"].get(params["name"].as_str().unwrap_or("")) {
                                Some(v) => serde_json::json!({ "id": id, "ok": true, "result": v }),
                                None => {
                                    serde_json::json!({ "id": id, "ok": false, "code": "unknown", "error": "No such model." })
                                }
                            }
                        }
                        "tailnet.get" => {
                            let t = st.get("tailnet").cloned().unwrap_or_else(|| {
                                serde_json::json!({"on": false, "address": null, "key": false, "problem": null, "found_tools": true})
                            });
                            serde_json::json!({ "id": id, "ok": true, "result": t })
                        }
                        "tailnet.set" => {
                            let mut t = st.get("tailnet").cloned().unwrap_or_else(|| {
                                serde_json::json!({"on": false, "address": null, "key": false, "problem": null, "found_tools": true})
                            });
                            let on = params["on"].as_bool().unwrap_or(false);
                            let found = params
                                .get("found_tools")
                                .and_then(|v| v.as_bool())
                                .or_else(|| t.get("found_tools").and_then(|v| v.as_bool()))
                                .unwrap_or(true);
                            if !on {
                                t = serde_json::json!({"on": false, "address": null, "key": false, "problem": null, "found_tools": found});
                            } else if t.get("problem").and_then(|p| p.as_str()).is_none()
                                && t.get("fail_on").and_then(|p| p.as_str()).is_none()
                            {
                                t["on"] = serde_json::json!(true);
                                t["found_tools"] = serde_json::json!(found);
                                if t.get("address").is_none_or(|a| a.is_null()) {
                                    t["address"] =
                                        serde_json::json!("https://desktop.example.ts.net/v1");
                                }
                                match params["key"].as_str().unwrap_or("keep") {
                                    "off" => t["key"] = serde_json::json!(false),
                                    "keep" => {}
                                    _ => t["key"] = serde_json::json!(true),
                                }
                            } else {
                                let problem = t
                                    .get("fail_on")
                                    .and_then(|p| p.as_str())
                                    .or_else(|| t.get("problem").and_then(|p| p.as_str()))
                                    .unwrap_or("Tailscale isn't installed.")
                                    .to_string();
                                t = serde_json::json!({"on": false, "address": null, "key": false, "problem": problem, "found_tools": found});
                            }
                            state.lock().unwrap()["tailnet"] = t.clone();
                            serde_json::json!({ "id": id, "ok": true, "result": t })
                        }
                        "tools" => {
                            serde_json::json!({ "id": id, "ok": true, "result": st["tools_state"] })
                        }
                        "tools.list" => {
                            let list = st["tools_list"].get(params["app"].as_str().unwrap_or("other")).cloned()
                                .unwrap_or_else(|| serde_json::json!({"app": params["app"], "tools": [], "count": 0, "description_chars": 0, "about_tokens": 0}));
                            serde_json::json!({ "id": id, "ok": true, "result": list })
                        }
                        "tools.registry" => {
                            let cur = params["cursor"].as_str().unwrap_or("").to_string();
                            let page = st["registry_pages"].get(&cur).cloned().unwrap_or_else(
                                || serde_json::json!({"entries": [], "next_cursor": null}),
                            );
                            serde_json::json!({ "id": id, "ok": true, "result": page })
                        }
                        "tools.plan" => {
                            let key = if let Some(name) = params["registry"]["name"].as_str() {
                                format!("registry:{name}")
                            } else {
                                format!("pasted:{}", params["pasted"].as_str().unwrap_or(""))
                            };
                            match st["plans"].get(&key) {
                                Some(p) => serde_json::json!({ "id": id, "ok": true, "result": p }),
                                None => {
                                    serde_json::json!({ "id": id, "ok": false, "code": "tool", "error": "No such plan." })
                                }
                            }
                        }
                        "tools.add" | "tools.update" => {
                            let update = method == "tools.update";
                            let plan = params["plan"].clone();
                            let tool_id = if update {
                                params["id"].as_str().unwrap_or("tool").to_string()
                            } else {
                                plan["id"].as_str().unwrap_or("tool").to_string()
                            };
                            let job: u64 = if update { 2 } else { 1 };
                            let prefix = if update { "tools.update" } else { "tools.add" };
                            let (dir, events, plan2, params2, id2) = (
                                dir.clone(),
                                events.clone(),
                                plan,
                                params.clone(),
                                tool_id.clone(),
                            );
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(60));
                                broadcast(
                                    &events,
                                    &serde_json::json!({
                                        "event": format!("{prefix}.progress"), "job": job,
                                        "id": id2, "line": "Installing the package…"
                                    }),
                                );
                                std::thread::sleep(Duration::from_millis(60));
                                // Save the added tool into tools.json, as the director would.
                                let p = dir.join("ai-home/.config/gimbal-ai/tools.json");
                                let mut cfg = gimbal_ai::tools::Tools::load(&p);
                                let values =
                                    params2["values"].as_object().cloned().unwrap_or_default();
                                let mut env = std::collections::BTreeMap::new();
                                let mut env_keys = Vec::new();
                                if let Some(obj) = plan2["env"].as_object() {
                                    for (k, v) in obj {
                                        if let Some(s) = v.as_str() {
                                            env.insert(k.clone(), s.to_string());
                                        }
                                    }
                                }
                                if let Some(settings) = plan2["settings"].as_array() {
                                    for s in settings {
                                        let name = s["name"].as_str().unwrap_or("").to_string();
                                        let secret = s["secret"].as_bool().unwrap_or(false);
                                        let target = s["target"].as_str().unwrap_or("env");
                                        let target_name =
                                            s["target_name"].as_str().unwrap_or(&name).to_string();
                                        if values.get(&name).and_then(|v| v.as_str()).is_some() {
                                            env.insert(
                                                target_name.clone(),
                                                values[&name].as_str().unwrap_or("").to_string(),
                                            );
                                        } else if secret {
                                            env_keys.push(if target == "env" {
                                                target_name
                                            } else {
                                                name
                                            });
                                        } else if let Some(d) = s["default"].as_str()
                                            && !values.contains_key(&name)
                                        {
                                            env.insert(target_name, d.to_string());
                                        }
                                    }
                                }
                                let grants: gimbal_ai::tools::Grants =
                                    serde_json::from_value(params2["grants"].clone())
                                        .unwrap_or_default();
                                let added = gimbal_ai::tools::Added {
                                    id: id2.clone(),
                                    title: plan2["title"].as_str().unwrap_or(&id2).to_string(),
                                    source: plan2["source"]
                                        .as_str()
                                        .unwrap_or("registry")
                                        .to_string(),
                                    registry_name: plan2["registry_name"]
                                        .as_str()
                                        .unwrap_or("")
                                        .to_string(),
                                    version: plan2["version"]
                                        .as_str()
                                        .unwrap_or("1.0.0")
                                        .to_string(),
                                    pin: String::new(),
                                    kind: plan2["kind"].as_str().unwrap_or("program").to_string(),
                                    package: plan2["package"].as_str().unwrap_or("").to_string(),
                                    command: plan2["program"].as_str().unwrap_or("").to_string(),
                                    args: plan2["args"]
                                        .as_array()
                                        .map(|a| {
                                            a.iter()
                                                .filter_map(|x| x.as_str().map(str::to_string))
                                                .collect()
                                        })
                                        .unwrap_or_default(),
                                    env,
                                    env_keys,
                                    url: plan2["url"].as_str().map(str::to_string),
                                    headers: std::collections::BTreeMap::new(),
                                    header_keys: Vec::new(),
                                    grants,
                                };
                                cfg.added.retain(|a| a.id != id2);
                                cfg.added.push(added);
                                let _ = cfg.save(&p);
                                broadcast(
                                    &events,
                                    &serde_json::json!({
                                        "event": format!("{prefix}.done"), "job": job, "id": id2,
                                        "tool_count": 2, "title": plan2["title"],
                                        "version": plan2["version"], "removed_keys": []
                                    }),
                                );
                            });
                            serde_json::json!({ "id": id, "ok": true, "result": { "job": job, "id": tool_id } })
                        }
                        // AI8d: a question answers with a step, then (when
                        // `assistant_approve` is set) a change to approve,
                        // or its answer.
                        "assistant.ask" | "assistant.run" => {
                            let (events, st2) = (events.clone(), st.clone());
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(80));
                                broadcast(
                                    &events,
                                    &serde_json::json!({
                                        "event": "assistant.step", "id": "a1", "job": "a1",
                                        "line": "Read /home/p/.config/mango/config.conf"
                                    }),
                                );
                                if let Some(ap) =
                                    st2.get("assistant_approve").filter(|a| !a.is_null())
                                {
                                    let mut ap = ap.clone();
                                    ap["event"] = serde_json::json!("assistant.approve");
                                    ap["id"] = serde_json::json!("a1");
                                    broadcast(&events, &ap);
                                } else {
                                    broadcast(
                                        &events,
                                        &serde_json::json!({
                                            "event": "assistant.done", "id": "a1", "job": "a1",
                                            "text": st2["assistant_text"].as_str().unwrap_or("It's in ~/.config/mango/config.conf, line 1."),
                                            "value": st2["assistant_value"]
                                        }),
                                    );
                                }
                            });
                            serde_json::json!({ "id": id, "ok": true, "result": { "id": "a1", "job": "a1" } })
                        }
                        "assistant.answer" => {
                            let events = events.clone();
                            let ask = params["ask"].clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(40));
                                broadcast(
                                    &events,
                                    &serde_json::json!({
                                    "event": "assistant.answered", "id": "a1", "ask": ask }),
                                );
                                broadcast(
                                    &events,
                                    &serde_json::json!({
                                    "event": "assistant.done", "id": "a1", "text": "Done as you said." }),
                                );
                            });
                            serde_json::json!({ "id": id, "ok": true, "result": { "answered": true } })
                        }
                        "assistant.stop" => {
                            let events = events.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(40));
                                broadcast(
                                    &events,
                                    &serde_json::json!({
                                    "event": "assistant.failed", "id": "a1", "message": "Stopped." }),
                                );
                            });
                            serde_json::json!({ "id": id, "ok": true, "result": { "stopped": true } })
                        }
                        "assistant.log" => {
                            let log = st
                                .get("assistant_log")
                                .cloned()
                                .filter(|v| !v.is_null())
                                .unwrap_or_else(|| serde_json::json!({"lines": []}));
                            serde_json::json!({ "id": id, "ok": true, "result": log })
                        }
                        "assistant.undo" => {
                            let changed = st["undo_changed_since"].as_bool().unwrap_or(false)
                                && !params["force"].as_bool().unwrap_or(false);
                            serde_json::json!({ "id": id, "ok": true, "result":
                                if changed { serde_json::json!({"undone": false, "changed_since": true, "path": "/home/p/x"}) }
                                else { serde_json::json!({"undone": true, "path": "/home/p/x"}) } })
                        }
                        "tools.test" => {
                            let id_s = params["id"].as_str().unwrap_or("");
                            let title = title_of(&dir, id_s);
                            serde_json::json!({ "id": id, "ok": true, "result": {
                                "ok": true, "message": format!("{title} offers 2 tools"), "ms": 1
                            }})
                        }
                        "tools.change" => {
                            serde_json::json!({ "id": id, "ok": true, "result": {"ok": true} })
                        }
                        "tools.remove" => {
                            let p = dir.join("ai-home/.config/gimbal-ai/tools.json");
                            let mut cfg = gimbal_ai::tools::Tools::load(&p);
                            let id_s = params["id"].as_str().unwrap_or("").to_string();
                            let mut keys = Vec::new();
                            if let Some(a) = cfg.added.iter().find(|a| a.id == id_s) {
                                keys.extend(a.env_keys.iter().cloned());
                                keys.extend(a.header_keys.iter().cloned());
                            }
                            cfg.added.retain(|a| a.id != id_s);
                            let _ = cfg.save(&p);
                            serde_json::json!({ "id": id, "ok": true, "result": {
                                "removed": true, "id": id_s, "keys": keys
                            }})
                        }
                        "tools.update.check" => {
                            serde_json::json!({ "id": id, "ok": true, "result": st["update_check"] })
                        }
                        // AI6 + AI7.
                        "recommend" if !st["recommend"].is_null() => {
                            serde_json::json!({ "id": id, "ok": true, "result": st["recommend"] })
                        }
                        "recommend" => {
                            serde_json::json!({ "id": id, "ok": false, "code": "bad", "error": "No." })
                        }
                        "models.downloads" => {
                            serde_json::json!({ "id": id, "ok": true, "result": st["downloads"] })
                        }
                        "hf.repo" => {
                            let text = params["text"].as_str().unwrap_or("").to_string();
                            match st["hf_repos"].get(&text) {
                                Some(v) => serde_json::json!({ "id": id, "ok": true, "result": v }),
                                None => serde_json::json!({ "id": id, "ok": false, "code": "hub",
                                    "error": "Hugging Face didn't answer. Check the internet connection and try again." }),
                            }
                        }
                        // AI7b: Maya's setup as a job; "old" for an older gimbal-maya.
                        "models.download.maya" if st["maya_error"].is_object() => {
                            serde_json::json!({ "id": id, "ok": false,
                                "code": st["maya_error"]["code"], "error": st["maya_error"]["error"] })
                        }
                        "models.download.maya" => {
                            serde_json::json!({ "id": id, "ok": true, "result": { "job": 7 } })
                        }
                        "models.download" if !st["download_error"].is_null() => {
                            serde_json::json!({ "id": id, "ok": false, "code": "space", "error": st["download_error"] })
                        }
                        "models.download"
                        | "models.download.pause"
                        | "models.download.resume"
                        | "models.download.cancel" => {
                            serde_json::json!({ "id": id, "ok": true, "result": { "job": 1 } })
                        }
                        // AI8e F2: a provider's models.
                        "assistant.models" => match st.get("assistant_models_error") {
                            Some(e) if e.is_string() => serde_json::json!({ "id": id, "ok": false,
                                "code": "assistant", "error": e }),
                            _ => serde_json::json!({ "id": id, "ok": true, "result":
                                st.get("assistant_models").cloned().unwrap_or_else(
                                    || serde_json::json!({"models": [], "listed": false, "endpoint": ""})) }),
                        },
                        // AI8e F3: a slow load, and a load that fails.
                        "load" if st["load_fail"].is_string() => {
                            std::thread::sleep(Duration::from_millis(
                                st["load_delay_ms"].as_u64().unwrap_or(0),
                            ));
                            serde_json::json!({ "id": id, "ok": false, "code": "engine",
                                "error": st["load_fail"] })
                        }
                        "load" if st["load_delay_ms"].is_u64() => {
                            std::thread::sleep(Duration::from_millis(
                                st["load_delay_ms"].as_u64().unwrap_or(0),
                            ));
                            serde_json::json!({ "id": id, "ok": true, "result": { "name": params["name"] } })
                        }
                        "load"
                            if !params["anyway"].as_bool().unwrap_or(false)
                                && memory_first
                                    .swap(false, std::sync::atomic::Ordering::SeqCst) =>
                        {
                            serde_json::json!({ "id": id, "ok": false, "code": "memory",
                                "error": "It may not fit.",
                                "result": { "need_mib": 51200, "usable_mib": 30000,
                                  "sentence": "Needs about 50 GB; 33 GB is free (RAM 20 GB, graphics cards 13 GB), keeping 3.5 GB for the screens." } })
                        }
                        _ => {
                            serde_json::json!({ "id": id, "ok": true, "result": { "name": params["name"] } })
                        }
                    };
                    if w.write_all(format!("{answer}\n").as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    f
}

/// The models as the director would list them, from the page's scan.
fn infos_for(ui: &Ui) -> serde_json::Value {
    let found = ui.ai.local.found.borrow().clone().unwrap();
    let mut out = Vec::new();
    for m in found.models.iter().filter(|m| !m.offline) {
        let name = gimbal_ai::names::base_name(m);
        out.push(serde_json::json!({
            "name": name, "key": m.key, "title": m.name,
            "engine": m.engines.first().map(|e| e.id()),
            "context": m.context.unwrap_or(32768), "trained_context": m.trained_context,
            "fits_context": (m.format == gimbal_ai::Format::Gguf).then_some(98304), "need_mib": null,
            "context_fixed": null, "loaded": false, "offline": false, "default": false,
            "settings": {}, "aliases": [],
            "projector": m.files.iter().any(|p| p.file_name().and_then(|n| n.to_str())
                .is_some_and(|n| n.to_lowercase().contains("mmproj")))
        }));
    }
    serde_json::Value::Array(out)
}

fn director_up(ui: &Ui) {
    crate::local_ai_director::refresh(&ui.ai.local);
    settle("the director's status", || {
        ui.ai.local.director.up.get() && ui.ai.local.director.status.borrow().is_some()
    });
    spin();
}

fn systemctl_calls(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("ai-systemctl")).unwrap_or_default()
}

/// AI4 T7: the status group (loaded, loading and waiting, the last swap,
/// memory, Unload), and "Local AI isn't running" with Start and the
/// journal when the director doesn't answer. The unit is started with its
/// marker once a scan finds a model.
#[gtk::test]
fn the_status_group_loaded_waiting_and_not_running() {
    let (ui, _, dir) = window_with_apps_then("ai4-status", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    fake.status(
        "loaded",
        serde_json::json!([{ "name": "gemma-4-e4b-q4", "engine": "llama-cpp", "context": 65536,
            "since": 1, "uses_mib": 6144, "outside": false, "answering": 0, "beside_others": false }]),
    );
    fake.status(
        "last_swap",
        serde_json::json!({ "from": "a", "to": "gemma-4-e4b-q4", "seconds": 42.3 }),
    );
    open_local(&ui);
    director_up(&ui);
    let d = &ui.ai.local.director;
    assert!(d.status_group.is_visible());
    assert_eq!(
        d.loaded_row.title(),
        "Loaded: gemma-4-e4b-q4 · llama.cpp · 64K context"
    );
    assert_eq!(d.loaded_row.subtitle().unwrap(), "Uses about 6 GB");
    assert!(d.unload.is_visible());
    assert_eq!(d.swap_row.title(), "Last swap: 42 s");
    let mem = d.memory_row.subtitle().unwrap().to_string();
    assert_eq!(
        mem,
        "RAM 116 GB free · screens' graphics card 17 GB free of 20 GB · graphics card 18 GB free of 20 GB"
    );
    assert!(!d.queue_row.is_visible() && !d.down_row.is_visible());
    // The unit and its marker follow "AI on and a model".
    assert!(systemctl_calls(&dir).contains("systemctl --user start gimbal-ai.service"));
    assert!(ui.ai.local.backend.dirs().marker().exists());
    // Unload.
    d.unload.emit_clicked();
    settle("the unload", || {
        fake.calls().iter().any(|c| c.starts_with("unload"))
    });
    assert!(
        fake.calls()
            .contains(&r#"unload {"name":"gemma-4-e4b-q4"}"#.to_string())
    );
    // A swap in progress: loading, and the queue.
    fake.status("loading", serde_json::json!("qwen4-35b-a3b-q4"));
    fake.status(
        "queue",
        serde_json::json!([{ "model": "qwen4-35b-a3b-q4", "count": 2 }]),
    );
    director_up(&ui);
    settle("loading shown", || {
        d.loaded_row.title().starts_with("Loading")
    });
    assert_eq!(d.loaded_row.title(), "Loading qwen4-35b-a3b-q4…");
    assert!(d.queue_row.is_visible());
    assert_eq!(d.queue_row.title(), "2 waiting for qwen4-35b-a3b-q4");
    assert!(!d.unload.is_visible());
    // Not running: Start, and its log under Details.
    fake.stop();
    std::fs::write(
        dir.join("ai-journal"),
        "gimbal-ai: 127.0.0.1:13300 is taken",
    )
    .unwrap();
    crate::local_ai_director::refresh(&ui.ai.local);
    settle("not running", || !d.up.get() && d.down_row.is_visible());
    assert_eq!(d.down_row.title(), "Local AI isn't running");
    assert!(!d.loaded_row.is_visible());
    assert_eq!(
        d.details_text.label(),
        "gimbal-ai: 127.0.0.1:13300 is taken"
    );
    let before = systemctl_calls(&dir)
        .matches("start gimbal-ai.service")
        .count();
    d.start.emit_clicked();
    settle("Start", || {
        systemctl_calls(&dir)
            .matches("start gimbal-ai.service")
            .count()
            > before
    });
}

/// AI4 T7: the opened row's Load now (the memory dialog, Load anyway), Set
/// as default, Context size with its line, both switches, the stable name.
#[gtk::test]
fn the_opened_row_loads_and_sets_the_models_settings() {
    let (ui, _, dir) = window_with_apps_then("ai4-row", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    fake.set("models", infos_for(&ui));
    director_up(&ui);
    settle("the infos", || {
        !ui.ai.local.director.infos.borrow().is_empty()
    });
    spin();
    let row = model_row(&ui, "Gemma 4 E4B");
    assert!(find_widget(row.upcast_ref(), "agent-local-loaded").is_none());
    row.set_expanded(true);
    let r: &gtk::Widget = row.upcast_ref();
    assert_eq!(
        named_row(r, "agent-local-name").subtitle().unwrap(),
        "gemma-4-e4b-q4"
    );
    // Context size: the trained maximum, the estimate's line, presets.
    let ctx = find_widget(r, "agent-local-context")
        .unwrap()
        .downcast::<adw::SpinRow>()
        .unwrap();
    assert_eq!(ctx.value(), 32768.0);
    let line = ctx.subtitle().unwrap().to_string();
    assert_eq!(line, "Up to 96K fits (estimate).");
    assert!(find_widget(r, "agent-local-context-128K").is_some());
    assert!(
        find_widget(r, "agent-local-context-256K").is_none(),
        "only up to 128K"
    );
    ctx.set_value(65536.0);
    settle("the context", || {
        fake.calls().contains(
            &r#"settings.set {"models":{"gemma-4-e4b-q4":{"context":65536}}}"#.to_string(),
        )
    });
    // Load now: it may not fit; Load anyway loads once with no check.
    let load = find_widget(r, "agent-local-load")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    assert_eq!(load.label().unwrap(), "Load now");
    load.emit_clicked();
    settle("the memory dialog", || {
        ui.ai.local.director.memory_dialog.borrow().is_some()
    });
    let (dlg, name) = ui.ai.local.director.memory_dialog.borrow().clone().unwrap();
    assert_eq!(name, "gemma-4-e4b-q4");
    assert_eq!(dlg.heading().unwrap(), "gemma-4-e4b-q4 may not fit");
    assert!(dlg.body().starts_with("Needs about 50 GB; 33 GB is free (RAM 20 GB, graphics cards 13 GB), keeping 3.5 GB for the screens."));
    assert_eq!(dlg.default_response().as_deref(), Some("cancel"));
    dlg.emit_by_name::<()>("response", &[&"anyway"]);
    settle("Load anyway", || {
        fake.calls()
            .contains(&r#"load {"anyway":true,"name":"gemma-4-e4b-q4"}"#.to_string())
    });
    assert!(
        fake.calls()
            .contains(&r#"load {"anyway":false,"name":"gemma-4-e4b-q4"}"#.to_string())
    );
    // Set as default, and the switches.
    let row = model_row(&ui, "Gemma 4 E4B");
    let r: &gtk::Widget = row.upcast_ref();
    find_widget(r, "agent-local-default-check")
        .unwrap()
        .downcast::<gtk::CheckButton>()
        .unwrap()
        .set_active(true);
    settle("the default", || {
        fake.calls()
            .contains(&r#"settings.set {"default_model":"gemma-4-e4b-q4"}"#.to_string())
    });
    for (w, key) in [
        ("agent-local-always", "always_load"),
        ("agent-local-beside", "beside_others"),
    ] {
        find_widget(r, w)
            .unwrap()
            .downcast::<adw::SwitchRow>()
            .unwrap()
            .set_active(true);
        let want = format!(r#"settings.set {{"models":{{"gemma-4-e4b-q4":{{"{key}":true}}}}}}"#);
        settle(key, || fake.calls().contains(&want));
    }
    // Maya's row: its own memory check.
    let maya = model_row(&ui, "Qwen4-35B-A3B");
    let mctx = find_widget(maya.upcast_ref(), "agent-local-context")
        .unwrap()
        .downcast::<adw::SpinRow>()
        .unwrap();
    assert_eq!(mctx.value(), 1_048_576.0);
    assert_eq!(
        mctx.subtitle().unwrap(),
        "Project Maya checks its own memory."
    );
}

/// AI4 T7: Advanced writes the director's settings (through it, or into
/// the file under its lock when it isn't running), and shows the address.
#[gtk::test]
fn advanced_sets_idle_unload_the_reserve_and_slow_down() {
    let (ui, _, dir) = window_with_apps_then("ai4-advanced", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    director_up(&ui);
    let d = &ui.ai.local.director;
    assert!(d.advanced.is_mapped());
    assert_eq!(
        ui.ai.local.devices.local_address.subtitle().unwrap(),
        "http://127.0.0.1:13300/v1"
    );
    assert_eq!(d.reserve.value(), 3.5);
    assert!(!d.slow.is_active());
    d.reserve.set_value(4.5);
    settle("the reserve", || {
        fake.calls()
            .contains(&r#"settings.set {"reserve_mib":4608}"#.to_string())
    });
    d.slow.set_active(true);
    settle("slow down", || {
        fake.calls()
            .contains(&r#"settings.set {"slow_when_busy":true}"#.to_string())
    });
    // A desktop: Off first, then the minutes.
    d.idle.set_selected(3);
    settle("idle", || {
        fake.calls()
            .contains(&r#"settings.set {"idle_unload_min":30}"#.to_string())
    });
    // Not running: straight into the file.
    fake.stop();
    crate::local_ai_director::refresh(&ui.ai.local);
    settle("not running", || !d.up.get());
    d.idle.set_selected(1);
    let path = ui.ai.local.backend.dirs().settings();
    settle("the file", || {
        gimbal_ai::Settings::load(&path).idle_unload_min == Some(5)
    });
}

/// AI4 + D16: with AI off, no status shows and no socket connection is
/// made; turning AI off stops the unit and removes its marker.
#[gtk::test]
fn with_ai_off_the_director_is_stopped_and_never_asked() {
    let (ui, _, dir) = window_with_apps_then("ai4-off", "no-device\n", |dir| {
        local_ai_fixture(dir);
        std::fs::write(dir.join("agents.json"), r#"{"enabled": false}"#).unwrap();
    });
    let fake = fake_director(&dir);
    let marker = ui.ai.local.backend.dirs().marker();
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(&marker, "").unwrap();
    crate::window::show_ai(&ui);
    crate::local_ai_director::refresh(&ui.ai.local);
    crate::local_ai_director::watch(&ui.ai.local);
    crate::local_ai_director::set(&ui.ai.local, serde_json::json!({ "slow_when_busy": true }));
    crate::local_ai_director::load(&ui.ai.local, "gemma-4-e4b-q4", false);
    spin();
    std::thread::sleep(Duration::from_millis(200));
    spin();
    assert_eq!(fake.connects.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        ui.ai
            .local
            .director
            .connects
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(!ui.ai.local.director.status_group.is_visible());
    // Switched on, then off: the unit is asked to stop, the marker goes.
    ui.ai.agents.enabled.set_active(true);
    ui.ai.agents.enabled.set_active(false);
    settle("the stop", || {
        systemctl_calls(&dir).contains("systemctl --user stop gimbal-ai.service")
    });
    assert!(!marker.exists());
    assert!(!ui.ai.local.director.status_group.is_visible());
    fake.stop();
}

/// AI4: "context size", "default model" and "unload" find Local AI;
/// AI4b: "calibrate" and "largest context".
#[gtk::test]
fn searching_for_the_directors_settings_opens_local_ai() {
    let ui = local_ui();
    for text in [
        "context size",
        "default model",
        "unload",
        "calibrate",
        "largest context",
    ] {
        search_for(&ui, text);
        assert_eq!(
            result_titles(&ui).first().map(String::as_str),
            Some("Local AI"),
            "{text}"
        );
    }
}

// ---- M41: most up to date or stable ----------------------------------------

/// The search fixture with both versions: Moonlight and Spotify newer on
/// the rolling builds, Ollama's recipe with a package.
fn versions_fixture(dir: &std::path::Path) {
    search_fixture(dir);
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1, "noChoice": ["R"],
            "flathub":{
              "com.moonlight_stream.Moonlight":{"attr":"moonlight-qt","name":"Moonlight","version":"6.2.0","latestVersion":"6.3.0","pname":"moonlight-qt","description":"Play your PC games on almost any device"},
              "com.spotify.Client":{"attr":"spotify","name":"Spotify","version":"1.2.95","latestVersion":"1.2.96","pname":"spotify","description":"Play music","unfree":true}},
            "needsSetup":["steam","docker"],
            "recipes":{
              "steam":{"name":"Steam","summary":"Valve's game store and launcher.","changes":["Install Steam"],"flathub":"com.valvesoftware.Steam","package":"steam","version":"1.0","latestVersion":"1.0","pname":"steam"},
              "docker":{"name":"Docker","summary":"Runs containers.","changes":["Turn on the Docker service"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("nixpkgs-packages.json"),
        r#"{"version":1,"rev":"x","latestRev":"y","packages":{
            "moonlight-qt":["moonlight-qt","6.2.0","Play your PC games on almost any device","https://moonlight-stream.org","moonlight",0],
            "moonlight-embedded":["moonlight-embedded","2.7.1","Open source implementation of NVIDIA's GameStream","https://github.com/moonlight-stream/moonlight-embedded","moonlight",0],
            "spotify":["spotify","1.2.95","Play music","https://www.spotify.com/","spotify",1],
            "steam":["steam","1.0","Digital distribution platform","","steam",1]},
            "latest":{"moonlight-qt":"6.3.0","spotify":"1.2.96","moonlight-embedded":"2.7.2"}}"#,
    )
    .unwrap();
}

fn named_row(w: &gtk::Widget, name: &str) -> adw::ActionRow {
    find_widget(w, name)
        .unwrap_or_else(|| panic!("no {name}"))
        .downcast::<adw::ActionRow>()
        .unwrap_or_else(|_| panic!("{name} isn't a row"))
}

fn named_expander(w: &gtk::Widget, name: &str) -> adw::ExpanderRow {
    find_widget(w, name)
        .unwrap_or_else(|| panic!("no {name}"))
        .downcast::<adw::ExpanderRow>()
        .unwrap_or_else(|_| panic!("{name} isn't an expander row"))
}

fn installed_apps(dir: &std::path::Path) -> gm_core::apps::Apps {
    gm_core::apps::Apps::parse(Some(&read(dir.join("apps.json")))).unwrap()
}

#[gtk::test]
fn installing_offers_both_versions_and_an_installed_app_switches() {
    use gm_core::apps::Channel;
    let (ui, _, dir) = window_with_apps_then("versions-install", "no-device\n", versions_fixture);
    settle("the catalog", || !ui.apps.catalog.borrow().is_empty());
    search(&ui, "moon");
    let ap = open_first(&ui);
    settle("both versions", || {
        find_widget(ap.kinds.upcast_ref(), "version-latest").is_some()
    });
    // B2: both, the default (most up to date) preselected, and the row
    // names the version it will install.
    let latest = named_row(ap.kinds.upcast_ref(), "version-latest");
    let stable = named_row(ap.kinds.upcast_ref(), "version-stable");
    assert_eq!(latest.title(), "Most up to date · 6.3.0");
    assert_eq!(stable.title(), "Stable · 6.2.0");
    assert_eq!(ap.channel.get(), None, "nothing picked: the default");
    let nix = find_widget(ap.kinds.upcast_ref(), "kind-nix")
        .unwrap()
        .downcast::<adw::ExpanderRow>()
        .unwrap();
    assert!(
        nix.subtitle().contains("Version 6.3.0"),
        "{}",
        nix.subtitle()
    );
    stable.emit_activate();
    assert_eq!(ap.channel.get(), Some(Channel::Stable));
    assert!(
        nix.subtitle().contains("Version 6.2.0"),
        "{}",
        nix.subtitle()
    );
    latest.emit_activate();
    assert_eq!(ap.channel.get(), Some(Channel::Latest));
    click(&ap, "install-nix");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    let n = installed_apps(&dir).nix("moonlight-qt").cloned().unwrap();
    assert_eq!(
        (n.channel, n.version.as_str()),
        (Some(Channel::Latest), "6.3.0")
    );
    // B3: installed, its track and the switch.
    settle("the track", || {
        find_widget(ap.kinds.upcast_ref(), "version-track").is_some()
    });
    assert_eq!(
        named_row(ap.kinds.upcast_ref(), "version-track").title(),
        "Most up to date · 6.3.0"
    );
    let switch = find_button(ap.kinds.upcast_ref(), "version-switch").unwrap();
    assert_eq!(switch.label().as_deref(), Some("Switch to stable"));
    switch.emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        installed_apps(&dir).nix("moonlight-qt").unwrap().channel,
        Some(Channel::Stable)
    );
    settle("the switch back", || {
        find_button(ap.kinds.upcast_ref(), "version-switch")
            .is_some_and(|b| b.label().as_deref() == Some("Switch to most up to date"))
    });
    back(&ui);

    // Stable picked on another app's page.
    search(&ui, "spotify");
    let ap = open_first(&ui);
    settle("both versions", || {
        find_widget(ap.kinds.upcast_ref(), "version-stable").is_some()
    });
    named_row(ap.kinds.upcast_ref(), "version-stable").emit_activate();
    click(&ap, "install-nix");
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    let n = installed_apps(&dir).nix("spotify").cloned().unwrap();
    assert_eq!(
        (n.channel, n.version.as_str()),
        (Some(Channel::Stable), "1.2.95")
    );
    back(&ui);
}

#[gtk::test]
fn the_library_has_the_default_row_the_card_and_the_held_notice() {
    use gm_core::apps::Channel;
    let (ui, _, dir) = window_with_apps_then("versions-library", "no-device\n", |dir| {
        versions_fixture(dir);
        std::fs::write(
            dir.join("apps.json"),
            r#"{"version": 1, "nixpkgs": [
                {"attr": "moonlight-qt", "name": "Moonlight", "version": "6.2.0"},
                {"attr": "spotify", "name": "Spotify", "version": "1.2.95"}],
               "recipes": [{"id": "docker", "name": "Docker", "users": ["kyle"]}]}"#,
        )
        .unwrap();
    });
    // B1: the row, "I want the most up to date" out of the box.
    assert!(ui.apps.versions_list.is_visible());
    assert_eq!(ui.apps.versions_row.title(), "When you install an app");
    assert_eq!(ui.apps.versions_row.selected(), 0);
    // Decision 6: the card, once the index is read.
    settle("the card", || ui.apps.versions_card.is_visible());
    let card = rows(&ui.apps.versions_card)[0].clone();
    assert_eq!(
        card.title(),
        "2 apps have newer versions. Use the most up to date versions?"
    );
    assert_eq!(
        card.subtitle().unwrap(),
        "Moonlight 6.2.0 → 6.3.0\nSpotify 1.2.95 → 1.2.96"
    );
    // Rows following the default say nothing; these are stable.
    let subtitle = |name: &str| {
        rows(&ui.apps.list)
            .into_iter()
            .find(|r| r.title() == name)
            .and_then(|r| r.subtitle())
            .unwrap_or_default()
            .to_string()
    };
    settle("the rows", || subtitle("Moonlight").contains("Stable"));
    assert!(!subtitle("Docker").contains("Stable"), "no choice, no word");
    // Not now: hidden, and remembered.
    find_button(ui.apps.versions_card.upcast_ref(), "versions-not-now")
        .unwrap()
        .emit_clicked();
    settle("the card to go", || !ui.apps.versions_card.is_visible());
    let s = gm_core::versions::Settings::parse(Some(&read(dir.join("settings.json")))).0;
    assert_eq!(s.not_now, ["moonlight-qt", "spotify"]);
    // It comes back for a new app with a newer version only; here, by hand.
    ui.apps.versions.borrow_mut().not_now.clear();
    crate::apps_page::draw(&ui.apps);
    assert!(ui.apps.versions_card.is_visible());
    // Switch them: apps.json only, for the next update.
    find_button(ui.apps.versions_card.upcast_ref(), "versions-switch")
        .unwrap()
        .emit_clicked();
    let outcome = finish(&ui);
    assert!(outcome.ok, "{}", outcome.message);
    let apps = installed_apps(&dir);
    assert_eq!(
        apps.nix("moonlight-qt").unwrap().channel,
        Some(Channel::Latest)
    );
    assert_eq!(apps.nix("spotify").unwrap().channel, Some(Channel::Latest));
    settle("the card to go", || !ui.apps.versions_card.is_visible());
    settle("the words to go", || {
        !subtitle("Moonlight").contains("Stable")
    });

    // The default, changed: saved, and the rows say what differs from it.
    ui.apps.versions_row.set_selected(1);
    let s = gm_core::versions::Settings::parse(Some(&read(dir.join("settings.json")))).0;
    assert_eq!(s.install_versions, Channel::Stable);
    settle("the rows", || {
        subtitle("Moonlight").contains("Most up to date")
    });

    // Decision 5: a held app says so, with Details.
    std::fs::write(
        dir.join("apps-held.json"),
        r#"{"moonlight-qt": {"rev": "abc", "narHash": "sha256-x", "why": "error: builder for '/nix/store/x-moonlight-qt-6.3.0.drv' failed with exit code 1", "name": "Moonlight", "version": "6.2.0"}}"#,
    )
    .unwrap();
    crate::apps_page::refresh(&ui.apps);
    settle("the notice", || {
        subtitle("Moonlight")
            .contains("Moonlight stays at 6.2.0 this week: the newer version didn't build")
    });
    let details = find_button(ui.apps.list.upcast_ref(), "held-details-moonlight-qt").unwrap();
    details.emit_clicked();
    settle("the details", || {
        ui.window
            .visible_dialog()
            .is_some_and(|d| d.widget_name() == "held-dialog-moonlight-qt")
    });
    let d = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    assert!(d.body().contains("moonlight-qt-6.3.0"), "{}", d.body());
    d.close();
    // Nowhere does the UI say "unstable" or "rolling".
    for text in [
        card.title().to_string(),
        subtitle("Moonlight"),
        ui.apps
            .versions_row
            .subtitle()
            .unwrap_or_default()
            .to_string(),
    ] {
        let t = text.to_lowercase();
        assert!(!t.contains("unstable") && !t.contains("rolling"), "{text}");
    }
}

#[gtk::test]
fn searching_stable_finds_the_version_row_in_the_library() {
    let (ui, _) = window("search-stable", "no-device\n");
    for text in ["stable", "up to date", "versions"] {
        search_for(&ui, text);
        assert!(
            result_titles(&ui).contains(&"When you install an app".to_string()),
            "{text}: {:?}",
            result_titles(&ui)
        );
    }
    search_for(&ui, "stable");
    let i = result_titles(&ui)
        .iter()
        .position(|t| t == "When you install an app")
        .unwrap();
    ui.results
        .row_at_index(i32::try_from(i).unwrap())
        .unwrap()
        .emit_activate();
    assert_eq!(ui.tabs.visible_child_name().as_deref(), Some("library"));
}

// ------------------------------------------------------- AI4b: calibration

/// `calibration`'s answer for a model.
fn calib_info(name: &str, result: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": name, "result": result, "old": null, "not_offered": null, "estimated": false,
        "quick_s": 240.0, "thorough_s": 2400.0, "running": null, "waiting": false,
        "on_battery": false,
    })
}

/// A finished result: 96K on the cards, 384K at all, and Thorough's rows.
fn calib_result(name: &str) -> serde_json::Value {
    serde_json::json!({
        "name": name, "key": "k", "engine": "llama-cpp", "mode": "thorough", "finished": true,
        "date": 1797170000,
        "on_cards": { "context": 98304, "screens_free_mib": 6144 },
        "at_all": { "context": 393216, "screens_free_mib": 4800 },
        "thorough_context": 98304,
        "rows": [
            { "length": 24576, "prompt_tokens": 24500, "prefill_tps": 2400.0, "generate_tps": 61.5, "answered": true, "found": true },
            { "length": 49152, "prompt_tokens": 49000, "prefill_tps": 1900.0, "generate_tps": 55.2, "answered": true, "found": false },
            { "length": 97280, "prompt_tokens": 97200, "prefill_tps": 1200.0, "generate_tps": 44.0, "answered": true, "found": true }
        ],
        "measured_against": { "ram_total_mib": 126189, "reserve_mib": 3584, "model_bytes": 1 }
    })
}

/// Opens Gemma's row with the director up and these calibrations.
fn calib_row(ui: &Ui, fake: &FakeDirector, calibs: serde_json::Value) -> adw::ExpanderRow {
    fake.set("models", infos_for(ui));
    fake.set("calibs", calibs.clone());
    director_up(ui);
    // The page's copy must be the one just set, not one from before (a
    // second call in a test would otherwise go on with the old one).
    let want: std::collections::BTreeMap<String, gimbal_ai::protocol::CalibInfo> =
        serde_json::from_value(calibs).unwrap();
    settle("the infos", || {
        !ui.ai.local.director.infos.borrow().is_empty()
            && *ui.ai.local.director.calibs.borrow() == want
    });
    spin();
    let row = model_row(ui, "Gemma 4 E4B");
    row.set_expanded(true);
    row
}

/// AI4b T4: Find the largest size that fits… opens the dialog with both
/// times; Start asks the director; on battery, Start is off.
#[gtk::test]
fn the_calibration_dialog_and_its_times() {
    let (ui, _, dir) = window_with_apps_then("ai4b-dialog", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    let row = calib_row(
        &ui,
        &fake,
        serde_json::json!({ "gemma-4-e4b-q4": calib_info("gemma-4-e4b-q4", serde_json::Value::Null) }),
    );
    let r: &gtk::Widget = row.upcast_ref();
    assert_eq!(
        named_row(r, "agent-local-calib").subtitle().unwrap(),
        "Gimbal can measure it on this computer."
    );
    let find = find_widget(r, "agent-local-calib-find")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    assert_eq!(find.label().unwrap(), "Find the largest size that fits…");
    find.emit_clicked();
    let d = ui.ai.local.director.calib_dialog.borrow().clone().unwrap();
    assert!(
        d.body()
            .starts_with("Gimbal loads this model at bigger and bigger sizes")
    );
    assert!(d.body().contains("Your work comes first"));
    let extra = d.extra_child().unwrap();
    let quick = find_widget(&extra, "agent-local-calib-quick")
        .unwrap()
        .downcast::<gtk::CheckButton>()
        .unwrap();
    let thorough = find_widget(&extra, "agent-local-calib-thorough")
        .unwrap()
        .downcast::<gtk::CheckButton>()
        .unwrap();
    assert_eq!(quick.label().unwrap(), "Quick: about 4 minutes");
    assert_eq!(
        thorough.label().unwrap(),
        "Thorough: about 40 minutes or more"
    );
    assert!(quick.is_active());
    assert!(d.is_response_enabled("start"));
    assert!(find_widget(&extra, "agent-local-calib-battery").is_none());
    thorough.set_active(true);
    d.emit_by_name::<()>("response", &[&"start"]);
    settle("calibrate", || {
        fake.calls().contains(
            &r#"calibrate {"at_all":false,"mode":"thorough","name":"gemma-4-e4b-q4"}"#.to_string(),
        )
    });
    // A laptop on battery: Start is off, and says why.
    let mut info = calib_info("gemma-4-e4b-q4", serde_json::Value::Null);
    info["on_battery"] = true.into();
    let row = calib_row(&ui, &fake, serde_json::json!({ "gemma-4-e4b-q4": info }));
    find_widget(row.upcast_ref(), "agent-local-calib-find")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    let d = ui.ai.local.director.calib_dialog.borrow().clone().unwrap();
    assert!(!d.is_response_enabled("start"));
    let l = find_widget(&d.extra_child().unwrap(), "agent-local-calib-battery")
        .unwrap()
        .downcast::<gtk::Label>()
        .unwrap();
    assert_eq!(l.label(), "Plug in to calibrate.");
    d.emit_by_name::<()>("response", &[&"cancel"]);
}

/// AI4b T4: while it runs, the row's subtitle and the status group say so
/// ("64K fits, trying 128K", "paused while you use it", "Waiting to
/// calibrate"), and Stop stops it.
#[gtk::test]
fn calibration_progress_in_the_row_and_the_status_group() {
    let (ui, _, dir) = window_with_apps_then("ai4b-progress", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    fake.status(
        "calibration",
        serde_json::json!({ "name": "gemma-4-e4b-q4", "mode": "quick", "phase": "quick",
            "step": 4, "of": 7, "size": 131072, "paused": false, "why": null,
            "on_cards": 65536, "at_all": 65536 }),
    );
    let row = calib_row(
        &ui,
        &fake,
        serde_json::json!({ "gemma-4-e4b-q4": calib_info("gemma-4-e4b-q4", serde_json::Value::Null) }),
    );
    assert_eq!(row.subtitle(), "Calibrating… 64K fits, trying 128K");
    let d = &ui.ai.local.director;
    assert!(d.calib_row.is_visible());
    assert_eq!(d.calib_row.title(), "Calibrating gemma-4-e4b-q4");
    assert_eq!(
        d.calib_row.subtitle().unwrap(),
        "Calibrating… 64K fits, trying 128K"
    );
    let stop = find_widget(row.upcast_ref(), "agent-local-calib-stop")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    stop.emit_clicked();
    settle("Stop", || {
        fake.calls()
            .contains(&r#"calibrate.cancel {"name":"gemma-4-e4b-q4"}"#.to_string())
    });
    // As it goes, the time left.
    fake.status(
        "calibration",
        serde_json::json!({ "name": "gemma-4-e4b-q4", "mode": "thorough", "phase": "thorough",
            "step": 2, "of": 3, "size": 16384, "paused": false, "left_s": 400.0 }),
    );
    drop(calib_row(
        &ui,
        &fake,
        serde_json::json!({ "gemma-4-e4b-q4": calib_info("gemma-4-e4b-q4", serde_json::Value::Null) }),
    ));
    settle("time left", || {
        model_row(&ui, "Gemma 4 E4B").subtitle()
            == "Calibrating… filling 16K tokens (2 of 3) · about 7 minutes left"
    });
    // Paused for a request.
    fake.status(
        "calibration",
        serde_json::json!({ "name": "gemma-4-e4b-q4", "mode": "quick", "phase": "quick",
            "step": 4, "of": 7, "size": 131072, "paused": true, "why": "a request came in" }),
    );
    let row = calib_row(
        &ui,
        &fake,
        serde_json::json!({ "gemma-4-e4b-q4": calib_info("gemma-4-e4b-q4", serde_json::Value::Null) }),
    );
    drop(row);
    settle("paused", || {
        model_row(&ui, "Gemma 4 E4B").subtitle() == "Calibrating… paused while you use it"
    });
    // Waiting behind another model.
    fake.status("calibration", serde_json::Value::Null);
    fake.status("calibration_waiting", serde_json::json!(["gemma-4-e4b-q4"]));
    let row = calib_row(
        &ui,
        &fake,
        serde_json::json!({ "gemma-4-e4b-q4": calib_info("gemma-4-e4b-q4", serde_json::Value::Null) }),
    );
    drop(row);
    settle("waiting", || {
        model_row(&ui, "Gemma 4 E4B").subtitle() == "Waiting to calibrate"
    });
    assert_eq!(d.calib_row.title(), "Waiting to calibrate");
}

/// AI4b T4: the result's two sizes, Thorough's table, and Use this size
/// (the first preselected) setting the context; an old result is greyed
/// with why and Use this size is off.
#[gtk::test]
fn the_result_and_use_this_size() {
    let (ui, _, dir) = window_with_apps_then("ai4b-result", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    let row = calib_row(
        &ui,
        &fake,
        serde_json::json!({ "gemma-4-e4b-q4": calib_info("gemma-4-e4b-q4", calib_result("gemma-4-e4b-q4")) }),
    );
    let r: &gtk::Widget = row.upcast_ref();
    let main = named_row(r, "agent-local-calib");
    let sub = main.subtitle().unwrap().to_string();
    assert!(
        sub.starts_with("Fits on the graphics cards: <b>96K</b> (full speed). Fits at all: <b>384K</b> (part of the model in RAM)."),
        "{sub}"
    );
    assert!(sub.contains("Measured "), "{sub}");
    assert!(find_widget(r, "agent-local-calib-again").is_some());
    // The table: three lengths.
    let cell = |i: usize, c: usize| {
        find_widget(r, &format!("agent-local-calib-cell-{i}-{c}"))
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap()
            .label()
            .to_string()
    };
    assert_eq!(cell(1, 0), "24K");
    assert_eq!(cell(1, 1), "2400 tokens/s");
    assert_eq!(cell(1, 2), "61.5 tokens/s");
    assert_eq!(cell(1, 3), "Yes");
    assert_eq!(cell(2, 3), "Yes, but didn't find the detail at the start");
    assert_eq!(cell(3, 0), "95K");
    // Use this size: the first (on the cards) is preselected.
    let choice = find_widget(r, "agent-local-calib-choice")
        .unwrap()
        .downcast::<gtk::DropDown>()
        .unwrap();
    assert_eq!(choice.selected(), 0);
    let use_b = find_widget(r, "agent-local-calib-use-button")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    assert!(use_b.is_sensitive());
    use_b.emit_clicked();
    settle("Use this size", || {
        fake.calls().contains(
            &r#"settings.set {"models":{"gemma-4-e4b-q4":{"context":98304}}}"#.to_string(),
        )
    });
    choice.set_selected(1);
    use_b.emit_clicked();
    settle("at all", || {
        fake.calls().contains(
            &r#"settings.set {"models":{"gemma-4-e4b-q4":{"context":393216}}}"#.to_string(),
        )
    });
    // Old: greyed, why, and Use this size off.
    let mut info = calib_info("gemma-4-e4b-q4", calib_result("gemma-4-e4b-q4"));
    info["old"] = "Measured before llama.cpp was updated; run it again.".into();
    drop(calib_row(
        &ui,
        &fake,
        serde_json::json!({ "gemma-4-e4b-q4": info }),
    ));
    settle("old", || {
        let row = model_row(&ui, "Gemma 4 E4B");
        row.set_expanded(true);
        find_widget(row.upcast_ref(), "agent-local-calib-old").is_some()
    });
    let row = model_row(&ui, "Gemma 4 E4B");
    let r: &gtk::Widget = row.upcast_ref();
    let old = named_row(r, "agent-local-calib-old");
    assert!(old.subtitle().unwrap().starts_with(
        "Measured before llama.cpp was updated; run it again. Fits on the graphics cards: 96K"
    ));
    assert!(
        !find_widget(r, "agent-local-calib-use")
            .unwrap()
            .is_sensitive()
    );
    assert!(find_widget(r, "agent-local-calib-again").is_some());
}

/// AI4b decision 5: Strata's and vLLM's rows say why instead of offering
/// it; T6: an Ollama model's Context size says what it sets, and Use
/// Ollama's own size appears once Gimbal has changed it.
#[gtk::test]
fn not_offered_rows_and_ollamas_context_size() {
    let (ui, _, dir) = window_with_apps_then("ai4b-off", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    let mut infos = infos_for(&ui);
    for i in infos.as_array_mut().unwrap() {
        if i["name"] == "gemma-4-e4b-q4" {
            i["calibration_off"] = "vLLM sizes its own memory".into();
        }
    }
    fake.set("models", infos.clone());
    fake.set("calibs", serde_json::json!({}));
    director_up(&ui);
    settle("the infos", || {
        ui.ai
            .local
            .director
            .infos
            .borrow()
            .iter()
            .any(|i| i.calibration_off.is_some())
    });
    spin();
    let row = model_row(&ui, "Gemma 4 E4B");
    row.set_expanded(true);
    let r: &gtk::Widget = row.upcast_ref();
    assert_eq!(
        named_row(r, "agent-local-calib-off").subtitle().unwrap(),
        "vLLM sizes its own memory."
    );
    assert!(find_widget(r, "agent-local-calib-find").is_none());
    // Ollama: the size is the model's own, set in Ollama.
    for i in infos.as_array_mut().unwrap() {
        if i["name"] == "gemma-4-e4b-q4" {
            i["calibration_off"] = serde_json::Value::Null;
            i["engine"] = "ollama".into();
            i["context"] = 16384.into();
            i["settings"] = serde_json::json!({ "ollama_own_ctx": 8192 });
        }
    }
    fake.set("models", infos);
    director_up(&ui);
    settle("ollama", || {
        ui.ai
            .local
            .director
            .infos
            .borrow()
            .iter()
            .any(|i| i.engine.as_deref() == Some("ollama"))
    });
    spin();
    let row = model_row(&ui, "Gemma 4 E4B");
    row.set_expanded(true);
    let r: &gtk::Widget = row.upcast_ref();
    let ctx = find_widget(r, "agent-local-context")
        .unwrap()
        .downcast::<adw::SpinRow>()
        .unwrap();
    assert!(ctx.is_sensitive());
    assert_eq!(ctx.value(), 16384.0);
    assert!(
        ctx.subtitle()
            .unwrap()
            .ends_with("Sets this model's size in Ollama, for every app that uses it.")
    );
    let own = find_widget(r, "agent-local-ollama-own")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    assert_eq!(own.label().unwrap(), "Use Ollama's own size");
    own.emit_clicked();
    settle("own size", || {
        fake.calls()
            .contains(&r#"settings.set {"models":{"gemma-4-e4b-q4":{"context":null}}}"#.to_string())
    });
}

// --------------------------------------------------------- AI8d the assistant

fn ask_ui(name: &str, agents: &str) -> (Rc<Ui>, PathBuf, FakeDirector) {
    let agents = agents.to_string();
    let (ui, _, dir) = window_with_apps_then(name, "no-device\n", move |dir| {
        std::fs::create_dir_all(dir.join("ai-home/.config/gimbal-ai")).unwrap();
        std::fs::write(dir.join("agents.json"), agents).unwrap();
    });
    let fake = fake_director(&dir);
    crate::window::show_ai(&ui);
    crate::ai_tab::refresh(&ui.ai);
    (ui, dir, fake)
}

fn open_ask(ui: &Rc<Ui>) {
    crate::ai_tab::show_ask(&ui.ai);
    settle("the Ask page", || ui.ai.ask.root.is_mapped());
}

fn send_question(ui: &Rc<Ui>, q: &str) {
    ui.ai.ask.entry.set_text(q);
    ui.ai.ask.send.emit_clicked();
}

/// AI8d decision 1: Ask is first in the AI tab while its function may run;
/// a question gets its step lines and answer; New question clears it.
#[gtk::test]
fn ask_answers_with_its_steps_and_new_question_clears_it() {
    let (ui, _dir, fake) = ask_ui("ask-basic", r#"{"enabled":true,"provider":"claude-code"}"#);
    assert!(ui.ai.ask_row.is_visible());
    open_ask(&ui);
    assert_eq!(ui.ai.content.visible_child_name().as_deref(), Some("ask"));
    assert!(ui.ai.ask.who.label().contains("Claude Code answers"));
    assert!(ui.ai.ask.who.label().contains("can't see your files"));
    assert!(
        !ui.ai.ask.web_box.is_visible(),
        "no search tool: no web switch"
    );
    send_question(&ui, "Where is my Mango config?");
    assert!(ui.ai.ask.stop.is_visible() && !ui.ai.ask.send.is_visible());
    settle("the answer", || ui.ai.ask.messages.borrow().len() == 2);
    let answer =
        find_named::<gtk::Label>(ui.ai.ask.root.upcast_ref(), "agent-ask-page-answer").unwrap();
    assert_eq!(
        answer.label(),
        "It's in ~/.config/mango/config.conf, line 1."
    );
    let step =
        find_named::<gtk::Label>(ui.ai.ask.root.upcast_ref(), "agent-ask-page-step").unwrap();
    assert_eq!(step.label(), "· Read /home/p/.config/mango/config.conf");
    assert!(ui.ai.ask.send.is_visible() && ui.ai.ask.job.borrow().is_none());
    let asked = fake
        .calls()
        .into_iter()
        .find(|c| c.starts_with("assistant.ask "))
        .unwrap();
    assert!(
        asked.contains(r#""web":false"#) && asked.contains("Where is my Mango config?"),
        "{asked}"
    );
    // A second question carries the conversation so far.
    send_question(&ui, "And the gaps?");
    settle("the second answer", || {
        ui.ai.ask.messages.borrow().len() == 4
    });
    let second = fake
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("assistant.ask "))
        .nth(1)
        .unwrap();
    assert!(
        second.contains(r#""role":"assistant""#) && second.contains("And the gaps?"),
        "{second}"
    );
    crate::ask_page::new_question(&ui.ai.ask);
    assert!(ui.ai.ask.messages.borrow().is_empty());
    assert!(ui.ai.ask.conversation.first_child().is_none());
}

/// Decision 6: the card shows the change, the folder can be widened up to
/// home, and the answer goes to the director; the card goes when answered.
#[gtk::test]
fn ask_shows_a_change_and_sends_the_answer() {
    let (ui, _dir, fake) = ask_ui(
        "ask-approve",
        r#"{"enabled":true,"provider":"claude-code"}"#,
    );
    fake.set(
        "assistant_approve",
        serde_json::json!({"ask": "c1", "path": "/home/p/.config/mango/config.conf",
            "folder": "/home/p/.config/mango", "home": "/home/p", "new": false,
            "diff": "--- /home/p/.config/mango/config.conf\n+++ /home/p/.config/mango/config.conf\n-gappih=10\n+gappih=4\n"}),
    );
    open_ask(&ui);
    send_question(&ui, "Make the gaps smaller.");
    settle("the card", || !ui.ai.ask.cards.borrow().is_empty());
    let card = ui.ai.ask.cards.borrow()[0].1.clone();
    let diff = find_named::<gtk::TextView>(card.upcast_ref(), "agent-ask-page-diff").unwrap();
    let b = diff.buffer();
    assert!(
        b.text(&b.start_iter(), &b.end_iter(), false)
            .contains("+gappih=4")
    );
    let pick = find_named::<gtk::DropDown>(card.upcast_ref(), "agent-ask-page-folder").unwrap();
    assert_eq!(pick.model().unwrap().n_items(), 3);
    pick.set_selected(1);
    for name in ["once", "always", "not_now", "never"] {
        assert!(
            find_button(card.upcast_ref(), &format!("agent-ask-page-approve-{name}")).is_some()
        );
    }
    find_button(card.upcast_ref(), "agent-ask-page-approve-always")
        .unwrap()
        .emit_clicked();
    settle("the answer", || ui.ai.ask.messages.borrow().len() == 2);
    assert!(ui.ai.ask.cards.borrow().is_empty(), "the card went");
    let sent = fake
        .calls()
        .into_iter()
        .find(|c| c.starts_with("assistant.answer "))
        .unwrap();
    assert!(
        sent.contains(r#""answer":"always""#) && sent.contains(r#""folder":"/home/p/.config""#),
        "{sent}"
    );
}

/// Stop ends the question; the page is ready for the next one.
#[gtk::test]
fn ask_stop_ends_the_question() {
    let (ui, _dir, fake) = ask_ui("ask-stop", r#"{"enabled":true,"provider":"claude-code"}"#);
    fake.set(
        "assistant_approve",
        serde_json::json!({"ask": "c1", "path": "/home/p/x", "folder": "/home/p",
                           "home": "/home/p", "new": true, "diff": "+x\n"}),
    );
    open_ask(&ui);
    send_question(&ui, "Write x.");
    settle("the card", || !ui.ai.ask.cards.borrow().is_empty());
    ui.ai.ask.stop.emit_clicked();
    settle("stopped", || ui.ai.ask.job.borrow().is_none());
    let answer =
        find_named::<gtk::Label>(ui.ai.ask.root.upcast_ref(), "agent-ask-page-answer").unwrap();
    assert_eq!(answer.label(), "Stopped.");
    assert!(ui.ai.ask.cards.borrow().is_empty());
    assert!(
        ui.ai.ask.messages.borrow().is_empty(),
        "an unanswered question isn't kept"
    );
    assert!(
        fake.calls()
            .iter()
            .any(|c| c.starts_with("assistant.stop "))
    );
}

/// D16: the Ask row follows its function's switch.
#[gtk::test]
fn the_ask_row_follows_its_switch() {
    let (ui, _dir, _fake) = ask_ui("ask-switch", r#"{"enabled":true,"provider":"claude-code"}"#);
    assert!(ui.ai.ask_row.is_visible());
    let row = ui
        .agents
        .functions
        .iter()
        .find(|(f, _)| *f == "ask")
        .map(|(_, r)| r.clone())
        .unwrap();
    row.set_active(false);
    spin();
    assert!(!ui.ai.ask_row.is_visible());
    row.set_active(true);
    spin();
    assert!(ui.ai.ask_row.is_visible());
}

/// Decisions 2, 4 and 9: Local AI's model from the director, the tool
/// switches, and Files (read-all, folders, never-read, the log and Undo).
#[gtk::test]
fn the_assistant_section_local_ai_tools_and_files() {
    let (ui, dir, fake) = ask_ui(
        "assistant-files",
        r#"{"enabled":true,"provider":"local-ai"}"#,
    );
    fake.set(
        "models",
        serde_json::json!([{"name": "qwen-a", "offline": false}, {"name": "gone", "offline": true},
                           {"name": "qwen-b", "offline": false}]),
    );
    fake.set(
        "tools_list",
        serde_json::json!({"gimbal": {"app": "gimbal", "tools": [
            {"name": "web_search", "title": "Search the web", "enabled": true},
            {"name": "artcraft_gen", "title": "Generate a picture", "enabled": false}]}}),
    );
    fake.set(
        "assistant_log",
        serde_json::json!({"lines": [{"kind": "file-write", "path": "/home/p/x", "time": "2026-12-16T10:00:00Z",
                                      "undo": "123-1", "can_undo": true}]}),
    );
    let page = ui.agents.clone();
    crate::agents_page::refresh_for_tests(&page);
    settle("the models", || {
        page.local_model.model().is_some_and(|m| m.n_items() == 2)
    });
    assert!(page.local_model.is_visible() && !page.model.is_visible());
    settle("the first model picked", || {
        std::fs::read_to_string(dir.join("agents.json"))
            .unwrap()
            .contains("qwen-a")
    });
    settle("the tools", || page.tools_rows.borrow().len() == 2);
    let art = page
        .tools_rows
        .borrow()
        .iter()
        .find(|(n, _)| n == "artcraft_gen")
        .unwrap()
        .1
        .clone();
    assert!(!art.is_active());
    art.set_active(true);
    let tools = gimbal_ai::tools::Tools::load(&dir.join("ai-home/.config/gimbal-ai/tools.json"));
    assert!(tools.on_for("gimbal", "artcraft_gen"));
    // Files.
    let files_path = dir.join("ai-home/.config/gimbal-ai/assistant.json");
    assert!(
        page.read_all
            .subtitle()
            .unwrap()
            .contains("stays on this computer")
    );
    page.read_all.set_active(true);
    assert!(gimbal_ai::assistant::Files::load(&files_path).read_all);
    crate::agents_page::add_folder(
        &page,
        std::path::Path::new("/home/p/Notes"),
        gimbal_ai::assistant::Access::Write,
    );
    crate::agents_page::add_never_read(&page, std::path::Path::new("/home/p/Private"));
    let f = gimbal_ai::assistant::Files::load(&files_path);
    assert_eq!(f.folders.len(), 1);
    assert_eq!(f.never_read, [PathBuf::from("/home/p/Private")]);
    assert!(
        find_widget(
            page.root.upcast_ref(),
            "agent-assistant-folder-/home/p/Notes"
        )
        .is_some()
    );
    // The log, and Undo.
    settle("the log", || {
        find_button(page.root.upcast_ref(), "agent-assistant-undo-123-1").is_some()
    });
    find_button(page.root.upcast_ref(), "agent-assistant-undo-123-1")
        .unwrap()
        .emit_clicked();
    settle("undone", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("assistant.undo "))
    });
    // Changed since: asked first.
    fake.set("undo_changed_since", serde_json::json!(true));
    crate::agents_page::undo_change(&page, "123-1", false);
    settle("the question", || {
        let mut all = Vec::new();
        all_widgets(ui.window.upcast_ref(), &mut all);
        gtk::Window::list_toplevels().iter().any(|w| {
            let mut ws = Vec::new();
            all_widgets(w, &mut ws);
            ws.iter()
                .any(|x| x.widget_name() == "agent-assistant-undo-dialog")
        }) || all
            .iter()
            .any(|x| x.widget_name() == "agent-assistant-undo-dialog")
    });
}

/// Decision 4: Gimbal's search tool counts only when set up and on for the
/// assistant.
#[gtk::test]
fn gimbals_search_counts_for_the_assistant_only_when_on() {
    let (ui, dir, _fake) = ask_ui(
        "ask-search",
        r#"{"enabled":true,"provider":"local-ai","model":"m"}"#,
    );
    let backend = crate::ask_page::backend_for(&ui.apps.source);
    assert!(!crate::ask_page::gimbal_search(&backend));
    let p = dir.join("ai-home/.config/gimbal-ai/tools.json");
    let mut t = gimbal_ai::tools::Tools::default();
    t.ready.insert(
        "searxng".into(),
        gimbal_ai::tools::Ready {
            on: true,
            ..Default::default()
        },
    );
    t.save(&p).unwrap();
    assert!(crate::ask_page::gimbal_search(&backend));
    t.set_tool("gimbal", "web_search", false);
    t.save(&p).unwrap();
    assert!(!crate::ask_page::gimbal_search(&backend));
    // Ask each time with the tool on: the page offers the switch.
    t.set_tool("gimbal", "web_search", true);
    t.save(&p).unwrap();
    open_ask(&ui);
    crate::ask_page::refresh(&ui.ai.ask);
    assert!(ui.ai.ask.web_box.is_visible());
}

/// AI8e F4: after Unload the row's Loaded label and button change without
/// the page being shown again; the page's own scan saying "loaded" doesn't
/// win over the director.
#[gtk::test]
fn unload_redraws_the_row_and_the_scan_doesnt_win() {
    let (ui, _, dir) = window_with_apps_then("ai8e-unload", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    let mut infos = infos_for(&ui);
    for m in infos.as_array_mut().unwrap() {
        if m["name"] == "gemma-4-e4b-q4" {
            m["loaded"] = serde_json::json!(true);
        }
    }
    fake.set("models", infos);
    director_up(&ui);
    settle("the infos", || {
        !ui.ai.local.director.infos.borrow().is_empty()
    });
    spin();
    // The page's own scan also saw it loaded (an engine said so).
    if let Some(f) = ui.ai.local.found.borrow_mut().as_mut() {
        for m in f.models.iter_mut() {
            if m.name == "Gemma 4 E4B" {
                m.loaded = true;
            }
        }
    }
    crate::local_ai_page::draw(&ui.ai.local);
    let row = model_row(&ui, "Gemma 4 E4B");
    assert!(find_widget(row.upcast_ref(), "agent-local-loaded").is_some());
    row.set_expanded(true);
    let unload = find_button(row.upcast_ref(), "agent-local-unload").expect("Unload");
    // The director unloads it; its list says so from now on.
    fake.set("models", infos_for(&ui));
    unload.emit_clicked();
    settle("the row redrawn", || {
        let row = model_row(&ui, "Gemma 4 E4B");
        find_widget(row.upcast_ref(), "agent-local-loaded").is_none()
            && find_button(row.upcast_ref(), "agent-local-load").is_some()
    });
    assert!(
        fake.calls()
            .contains(&r#"unload {"name":"gemma-4-e4b-q4"}"#.to_string())
    );
}

fn pick_provider(ui: &Rc<Ui>, p: gm_core::assistant::Provider) {
    let at = gm_core::assistant::Provider::ALL
        .iter()
        .position(|x| *x == p)
        .unwrap();
    ui.agents.provider.set_selected(at as u32);
    spin();
}

/// AI8e F1: choosing Local AI shows Ask once the director's model list
/// arrives, with nothing else done; each provider keeps its own model.
#[gtk::test]
fn local_ai_shows_ask_once_its_model_arrives() {
    use gm_core::assistant::Provider;
    let (ui, dir, fake) = ask_ui(
        "ai8e-ask-local",
        r#"{"enabled":true,"provider":"claude-code","model":"haiku"}"#,
    );
    fake.set(
        "models",
        serde_json::json!([{"name": "qwen-a", "offline": false}, {"name": "gone", "offline": true}]),
    );
    assert!(ui.ai.ask_row.is_visible());
    pick_provider(&ui, Provider::LocalAi);
    settle("Ask back with Local AI's first model", || {
        ui.ai.ask_row.is_visible()
            && std::fs::read_to_string(dir.join("agents.json"))
                .unwrap()
                .contains(r#""model": "qwen-a""#)
    });
    let saved = std::fs::read_to_string(dir.join("agents.json")).unwrap();
    assert!(saved.contains(r#""claude-code": "haiku""#), "{saved}");
    assert_eq!(
        ui.agents.local_model.model().unwrap().n_items(),
        1,
        "haiku isn't one of Local AI's models"
    );
    // Back to Claude Code: its own model.
    pick_provider(&ui, Provider::ClaudeCode);
    assert_eq!(ui.agents.model.text(), "haiku");
    pick_provider(&ui, Provider::LocalAi);
    settle("Local AI's own model again", || {
        ui.agents.model.text() == "qwen-a"
    });
}

/// AI8e F1: a 0.62.0 file whose Local AI model is another provider's name
/// gets the first real model; an offline one it has stays, marked.
#[gtk::test]
fn local_ai_keeps_only_models_it_has() {
    let (ui, dir, fake) = ask_ui(
        "ai8e-local-names",
        r#"{"enabled":true,"provider":"local-ai","model":"gone"}"#,
    );
    fake.set(
        "models",
        serde_json::json!([{"name": "qwen-a", "offline": false}, {"name": "gone", "offline": true}]),
    );
    let page = ui.agents.clone();
    crate::agents_page::refresh_for_tests(&page);
    settle("the list", || {
        page.local_model.model().is_some_and(|m| m.n_items() == 2)
    });
    let list = page
        .local_model
        .model()
        .unwrap()
        .downcast::<gtk::StringList>()
        .unwrap();
    assert_eq!(list.string(0).unwrap(), "gone (not connected)");
    assert_eq!(page.local_model.selected(), 0);
    assert!(!page.open_local.is_visible());
    // Another provider's name is dropped.
    std::fs::write(
        dir.join("agents.json"),
        r#"{"enabled":true,"provider":"local-ai","model":"haiku"}"#,
    )
    .unwrap();
    page.saved_for_tests(ui.agents.source.agents());
    crate::agents_page::refresh_for_tests(&page);
    settle("the first model instead", || {
        std::fs::read_to_string(dir.join("agents.json"))
            .unwrap()
            .contains(r#""model": "qwen-a""#)
    });
    assert!(ui.ai.ask_row.is_visible());
}

/// AI8e F1: Local AI not running: the row says so, Ask stays hidden, and
/// Open Local AI opens it.
#[gtk::test]
fn local_ai_down_offers_open_local_ai() {
    let (ui, _dir, fake) = ask_ui(
        "ai8e-local-down",
        r#"{"enabled":true,"provider":"local-ai"}"#,
    );
    fake.stop();
    let page = ui.agents.clone();
    crate::agents_page::refresh_for_tests(&page);
    settle("Open Local AI", || page.open_local.is_visible());
    assert_eq!(
        page.local_model.subtitle().unwrap(),
        "Local AI isn't running. Open Local AI to start it."
    );
    assert!(!ui.ai.ask_row.is_visible());
    page.open_local.emit_clicked();
    spin();
    assert_eq!(
        ui.ai.sidebar.selected_row().as_ref(),
        Some(&ui.ai.local_row)
    );
}

/// AI8e F3: Load now changes the page at once (before any event): the
/// button reads "Loading…" and can't be clicked again, the status says
/// "Loading <name>…"; a failed load puts the button back.
#[gtk::test]
fn load_now_shows_at_once_and_a_failure_puts_it_back() {
    let (ui, _, dir) = window_with_apps_then("ai8e-loading", "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    fake.set("models", infos_for(&ui));
    fake.set("load_delay_ms", serde_json::json!(4000));
    fake.memory_first
        .store(false, std::sync::atomic::Ordering::SeqCst);
    director_up(&ui);
    settle("the infos", || {
        !ui.ai.local.director.infos.borrow().is_empty()
    });
    spin();
    let row = model_row(&ui, "Gemma 4 E4B");
    row.set_expanded(true);
    find_button(row.upcast_ref(), "agent-local-load")
        .expect("Load now")
        .emit_clicked();
    // No event has come and the call hasn't answered: the page says so
    // anyway.
    let d = &ui.ai.local.director;
    assert_eq!(d.loaded_row.title(), "Loading gemma-4-e4b-q4…");
    let row = model_row(&ui, "Gemma 4 E4B");
    let b = find_button(row.upcast_ref(), "agent-local-load").unwrap();
    assert!(!b.is_sensitive());
    assert!(find_label(b.upcast_ref(), "Loading…"));
    assert!(row.is_expanded(), "the open row stays open");
    // The director's step, in words.
    fake.status(
        "load_step",
        serde_json::json!({"model": "gemma-4-e4b-q4", "step": "unloading", "other": "qwen-b"}),
    );
    crate::local_ai_director::refresh(&ui.ai.local);
    settle("the step", || {
        d.loaded_row
            .subtitle()
            .is_some_and(|s| s == "Unloading qwen-b first")
    });
    settle("the seconds", || d.loaded_row.title().ends_with(" s"));
    settle("answered", || d.pending.borrow().is_none());
    fake.status("load_step", serde_json::Value::Null);
    // A load that fails: the alert, and the button is back.
    fake.set(
        "load_fail",
        serde_json::json!("llama.cpp couldn't load it: out of memory"),
    );
    fake.set("load_delay_ms", serde_json::json!(300));
    let row = model_row(&ui, "Gemma 4 E4B");
    row.set_expanded(true);
    find_button(row.upcast_ref(), "agent-local-load")
        .unwrap()
        .emit_clicked();
    assert!(d.pending.borrow().is_some());
    settle("the failure", || d.pending.borrow().is_none());
    spin();
    let row = model_row(&ui, "Gemma 4 E4B");
    let b = find_button(row.upcast_ref(), "agent-local-load").unwrap();
    assert!(b.is_sensitive());
    assert_eq!(b.label().unwrap(), "Load now");
    assert_ne!(d.loaded_row.title(), "Loading gemma-4-e4b-q4…");
}

/// AI8e F3: the load steps in words.
#[test]
fn load_steps_in_words() {
    let st = |step: &str, other: Option<&str>| gimbal_ai::protocol::LoadStep {
        model: "m".into(),
        step: step.into(),
        other: other.map(str::to_string),
    };
    use crate::local_ai_director::step_words;
    assert_eq!(
        step_words(&st("queued", Some("qwen"))),
        "Waiting for qwen to finish an answer"
    );
    assert_eq!(
        step_words(&st("unloading", Some("qwen"))),
        "Unloading qwen first"
    );
    assert_eq!(step_words(&st("memory", None)), "Checking memory…");
    assert_eq!(step_words(&st("starting", None)), "Starting it…");
    assert_eq!(step_words(&st("later", None)), "");
}

/// AI8e F3: a question to a Local AI model that has to load says so.
#[gtk::test]
fn ask_says_local_ai_is_getting_ready() {
    let (ui, _dir, fake) = ask_ui(
        "ai8e-ask-ready",
        r#"{"enabled":true,"provider":"local-ai","model":"qwen-a"}"#,
    );
    fake.set(
        "models",
        serde_json::json!([{"name": "qwen-a", "offline": false}]),
    );
    fake.set("assistant_text", serde_json::json!("Fine."));
    open_ask(&ui);
    send_question(&ui, "hello");
    // The turn is drawn at once; the fake answers 80 ms later.
    crate::ask_page::on_event(
        &ui.ai.ask,
        &serde_json::json!({"event": "loading", "model": "qwen-a", "step": "memory"}),
    );
    let ready = || {
        find_widget(ui.ai.ask.conversation.upcast_ref(), "agent-ask-page-ready")
            .and_then(|w| w.downcast::<gtk::Label>().ok())
            .map(|l| l.label().to_string())
    };
    assert_eq!(ready().unwrap(), "· Getting qwen-a ready… Checking memory…");
    crate::ask_page::on_event(
        &ui.ai.ask,
        &serde_json::json!({"event": "loaded", "model": "qwen-a"}),
    );
    assert_eq!(ready().unwrap(), "· qwen-a is ready");
    // Another model's load isn't this question's.
    crate::ask_page::on_event(
        &ui.ai.ask,
        &serde_json::json!({"event": "loading", "model": "other", "step": "memory"}),
    );
    assert_eq!(ready().unwrap(), "· qwen-a is ready");
}

fn strings(row: &adw::ComboRow) -> Vec<String> {
    let m = row.model().unwrap().downcast::<gtk::StringList>().unwrap();
    (0..m.n_items())
        .map(|i| m.string(i).unwrap().to_string())
        .collect()
}

/// AI8e F2: a local or other server: Connect reads its models into a
/// drop-down (Other… last), a pick is saved, the address that answered
/// is kept; a model the server dropped is marked; Other… shows the typed
/// row; a server with no list says so.
#[gtk::test]
fn connect_lists_a_servers_models() {
    let (ui, dir, fake) = ask_ui(
        "ai8e-connect",
        r#"{"enabled":true,"provider":"compatible","endpoint":"","model":""}"#,
    );
    fake.set(
        "assistant_models",
        serde_json::json!({"models": ["deepseek-v4.1-flash:cloud", "qwen-b"], "listed": true,
                           "endpoint": "http://127.0.0.1:11434/v1"}),
    );
    let page = ui.agents.clone();
    assert!(page.endpoint.is_visible() && page.connect.is_visible());
    assert!(!page.model_list.is_visible() && page.model.is_visible());
    page.endpoint.set_text("127.0.0.1:11434");
    spin();
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| c.starts_with("assistant.models")),
        "typing doesn't connect"
    );
    page.connect.emit_clicked();
    settle("the list", || page.model_list.is_visible());
    // No model saved yet: the first one is picked.
    settle("the first model", || {
        page.model.text() == "deepseek-v4.1-flash:cloud"
    });
    assert!(
        fake.calls().contains(
            &r#"assistant.models {"endpoint":"127.0.0.1:11434","provider":"compatible"}"#
                .to_string()
        ),
        "{:?}",
        fake.calls()
    );
    assert_eq!(
        strings(&page.model_list),
        ["deepseek-v4.1-flash:cloud", "qwen-b", "Other…"]
    );
    assert!(!page.model.is_visible());
    assert_eq!(page.connect_line.label(), "Connected: 2 models.");
    assert_eq!(page.endpoint.text(), "http://127.0.0.1:11434/v1");
    page.model_list.set_selected(1);
    // The save is written off the main thread: wait for it (one spin
    // wasn't always enough on a busy machine, AI6 + AI7's check).
    settle("the pick saved", || {
        std::fs::read_to_string(dir.join("agents.json"))
            .unwrap_or_default()
            .contains(r#""model": "qwen-b""#)
    });
    let saved = std::fs::read_to_string(dir.join("agents.json")).unwrap();
    assert!(saved.contains(r#""model": "qwen-b""#), "{saved}");
    assert!(
        saved.contains(r#""endpoint": "http://127.0.0.1:11434/v1""#),
        "{saved}"
    );
    // Other…: the typed row.
    page.model_list.set_selected(2);
    spin();
    assert!(page.model.is_visible());
    // The server drops the saved model: it's marked.
    fake.set(
        "assistant_models",
        serde_json::json!({"models": ["deepseek-v4.1-flash:cloud"], "listed": true, "endpoint": ""}),
    );
    page.model.set_text("qwen-b");
    page.model_list.set_selected(0);
    spin();
    page.connect.emit_clicked();
    settle("the new list", || strings(&page.model_list).len() == 2);
    page.model.set_text("qwen-b");
    spin();
    assert_eq!(
        strings(&page.model_list),
        [
            "qwen-b (not on the server)",
            "deepseek-v4.1-flash:cloud",
            "Other…"
        ]
    );
    // A server that lists nothing: the typed row and a line.
    fake.set(
        "assistant_models",
        serde_json::json!({"models": [], "listed": false, "endpoint": "http://127.0.0.1:9/v1"}),
    );
    page.connect.emit_clicked();
    settle("no list", || !page.model_list.is_visible());
    assert!(page.model.is_visible());
    assert_eq!(
        page.connect_line.label(),
        "The server answered, but didn't list its models. Type the model's name below."
    );
    // Unreachable.
    fake.set(
        "assistant_models_error",
        serde_json::json!("Couldn't reach 127.0.0.1:9."),
    );
    page.connect.emit_clicked();
    settle("the error", || {
        page.connect_line.label() == "Couldn't reach 127.0.0.1:9."
    });
}

/// AI8e F2: a saved model the server no longer has is marked, and
/// OpenAI's list comes once its provider is chosen.
#[gtk::test]
fn a_dropped_model_is_marked_and_online_providers_list_too() {
    let (ui, _dir, fake) = ask_ui(
        "ai8e-dropped",
        r#"{"enabled":true,"provider":"compatible","endpoint":"http://127.0.0.1:11434/v1","model":"old-model"}"#,
    );
    fake.set(
        "assistant_models",
        serde_json::json!({"models": ["qwen-b"], "listed": true, "endpoint": "http://127.0.0.1:11434/v1"}),
    );
    let page = ui.agents.clone();
    crate::agents_page::list_models(&page, true);
    settle("the list", || page.model_list.is_visible());
    assert_eq!(
        strings(&page.model_list),
        ["old-model (not on the server)", "qwen-b", "Other…"]
    );
    assert_eq!(page.model_list.selected(), 0);
    fake.set(
        "assistant_models",
        serde_json::json!({"models": ["gpt-5", "gpt-6"], "listed": true, "endpoint": ""}),
    );
    pick_provider(&ui, gm_core::assistant::Provider::Openai);
    settle("OpenAI's list", || {
        page.model_list.is_visible() && strings(&page.model_list).contains(&"gpt-6".to_string())
    });
    assert!(!page.endpoint.is_visible());
    assert!(
        fake.calls()
            .iter()
            .any(|c| c.starts_with("assistant.models") && c.contains(r#""provider":"openai""#))
    );
}

/// Kyle's real Maya plan (Dec 17, read with `gimbal-maya delete-plan`,
/// nothing deleted).
const KYLES_MAYA_PLAN: &str = r#"{"ok": true, "why": null, "items": [{"path": "/home/kyle/Maya-models/Qwen4-35B-A3B", "what": "folder", "bytes": 31097163746, "linked": 0}, {"path": "/home/kyle/.local/share/gimbal-maya/project-maya/maya-qwen4-fitq-4.0bpw.log", "what": "log", "bytes": 4356104, "linked": 0}, {"path": "/home/kyle/Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf", "what": "refusal-direction", "bytes": 8640, "linked": 0}], "bytes": 31101528490, "folder": "/home/kyle/Maya-models/Qwen4-35B-A3B", "gguf": 1, "pack": true, "vision": true, "drafter": null, "drafter_users": [], "shared": [], "linked": 0, "kept": []}"#;

/// AI8e F5: Maya's dialog says what the model's folder holds, names the
/// log and the refusal-direction file, and that Maya's settings go too.
#[test]
fn the_maya_dialog_says_what_goes() {
    let root = std::env::temp_dir().join(format!("gm-ai8e-parts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home/kyle");
    let put = |p: &str, n: usize| {
        let f = home.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, vec![0u8; n]).unwrap();
    };
    put(
        "Maya-models/Qwen4-35B-A3B/Qwen4-35B-A3B-FITQ-4.0bpw/model.fitq",
        3_000_000,
    );
    put(
        "Maya-models/Qwen4-35B-A3B/maya-qwen4moe/tokenizer/t",
        120_000,
    );
    put("Maya-models/Qwen4-35B-A3B/mmproj-F16.gguf", 900_000);
    put("Maya-models/Qwen4-35B-A3B/.maya-verified.json", 83);
    let json = KYLES_MAYA_PLAN.replace("/home/kyle", &home.display().to_string());
    let plan = gimbal_ai::engines::maya::plan_from("Qwen4-35B-A3B", &json).unwrap();
    let lines = crate::local_ai_page::item_lines(&plan, &home);
    assert_eq!(
        lines,
        [
            "~/Maya-models/Qwen4-35B-A3B  (31 GB)",
            "    the model (Qwen4-35B-A3B-FITQ-4.0bpw), 3 MB",
            "    its picture reader, 900 KB",
            "    Maya's prepared copy of it, 120 KB",
            "    other files, 83 bytes",
            "its log: ~/.local/share/gimbal-maya/project-maya/maya-qwen4-fitq-4.0bpw.log  (4 MB)",
            "its refusal-direction file: ~/Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf  (9 KB)",
            "Maya's settings for it and its start script",
        ]
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// AI8e F5: Maya's downloads no model runs from: the Maya row offers
/// them, each with Delete (and a second question); an older gimbal-maya
/// without the list shows no button.
#[gtk::test]
fn maya_files_no_model_uses() {
    let (ui, _, dir) = window_with_apps_then("ai8e-leftovers", "no-device\n", |dir| {
        local_ai_fixture(dir);
        let rec = gimbal_ai::sys::Recorded::new(&dir.join("ai-rec"));
        rec.answer(
            "gimbal-maya leftovers",
            r#"{"folders": ["/m"], "items": [{"path": "/m/GLM-5.3", "name": "GLM-5.3", "bytes": 264000000000,
                "folder": true, "pack": true, "hub": true, "modified": 1}], "bytes": 264000000000}"#,
        );
        rec.answer(
            "gimbal-maya delete-leftover /m/GLM-5.3",
            r#"{"deleted": "/m/GLM-5.3", "freed": 264000000000}"#,
        );
    });
    open_local(&ui);
    let button = || {
        find_button(
            ui.ai.local.engines_list.upcast_ref(),
            "agent-local-maya-leftovers",
        )
    };
    settle("the button", || button().is_some());
    button().unwrap().emit_clicked();
    let d = ui.ai.local.leftovers_dialog.borrow().clone().unwrap();
    assert_eq!(d.heading().unwrap(), "Files no Maya model uses");
    let mut ws = Vec::new();
    all_widgets(d.extra_child().unwrap().upcast_ref(), &mut ws);
    let rows: Vec<String> = ws
        .iter()
        .filter_map(|w| w.downcast_ref::<adw::ActionRow>())
        .map(|r| format!("{} | {}", r.title(), r.subtitle().unwrap_or_default()))
        .collect();
    assert_eq!(
        rows,
        ["/m/GLM-5.3 | A folder, with a copy Maya prepared, downloaded from Hugging Face, 264 GB"]
    );
    find_button(
        d.extra_child().unwrap().upcast_ref(),
        "agent-local-leftover-delete-0",
    )
    .unwrap()
    .emit_clicked();
    let c = ui.ai.local.leftovers_dialog.borrow().clone().unwrap();
    assert_eq!(c.heading().unwrap(), "Delete GLM-5.3?");
    // The answer changes: nothing is left.
    let rec = gimbal_ai::sys::Recorded::new(&dir.join("ai-rec"));
    rec.answer(
        "gimbal-maya leftovers",
        r#"{"folders": ["/m"], "items": [], "bytes": 0}"#,
    );
    c.emit_by_name::<()>("response", &[&"delete"]);
    settle("deleted", || {
        ui.ai.local.last_note.borrow().as_str() == "GLM-5.3 is deleted: 264 GB freed."
    });
    assert!(
        rec.calls()
            .contains(&"run gimbal-maya delete-leftover /m/GLM-5.3".to_string())
    );
    settle("no button now", || button().is_none());
}

fn engines_fixture(dir: &std::path::Path) {
    local_ai_fixture(dir);
    std::fs::write(
        dir.join("apps.json"),
        serde_json::json!({"version": 1, "recipes": [{"id": "maya", "name": "Project Maya",
            "users": [crate::apps_page::fake_user()]}]})
        .to_string(),
    )
    .unwrap();
    let rec = gimbal_ai::sys::Recorded::new(&dir.join("ai-rec"));
    rec.answer(
        "gimbal-maya delete maya-qwen4-fitq-4.0bpw",
        r#"{"deleted": "maya-qwen4-fitq-4.0bpw.json", "freed": 31097182226, "files": true}"#,
    );
}

fn engine_row(ui: &Ui, id: gimbal_ai::EngineId) -> adw::ActionRow {
    ui.ai
        .local
        .engine_rows
        .borrow()
        .iter()
        .find(|(e, _)| *e == id)
        .map(|(_, r)| r.clone())
        .unwrap()
}

/// AI8e F6: Remove… on an engine Gimbal installed (an apps.json entry),
/// none on one it didn't; the dialog says what's loaded, what stays, the
/// default, and offers Maya's models; Remove unloads, deletes Maya's
/// models when ticked, removes it through the Library's Remove, clears
/// the default and looks again.
#[gtk::test]
fn engines_gimbal_installed_can_be_removed() {
    use gimbal_ai::EngineId;
    let (ui, _, dir) = window_with_apps_then("ai8e-engines", "no-device\n", engines_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    let maya = engine_row(&ui, EngineId::Maya);
    assert!(find_button(maya.upcast_ref(), "agent-local-remove-engine-maya").is_some());
    let llama = engine_row(&ui, EngineId::LlamaCpp);
    assert!(find_button(llama.upcast_ref(), "agent-local-remove-engine-llama-cpp").is_none());
    assert!(
        llama
            .subtitle()
            .unwrap()
            .contains("Installed outside Gimbal"),
        "{}",
        llama.subtitle().unwrap()
    );
    // The director knows Maya's model: loaded, and the default.
    let key = ui
        .ai
        .local
        .found
        .borrow()
        .as_ref()
        .unwrap()
        .models
        .iter()
        .find(|m| m.registered_with(EngineId::Maya).is_some())
        .unwrap()
        .key
        .clone();
    fake.set(
        "models",
        serde_json::json!([{"name": "qwen4-35b-a3b-q4", "key": key, "title": "Qwen4-35B-A3B",
            "engine": "maya", "context": 1048576, "trained_context": 1048576, "fits_context": null,
            "need_mib": null, "context_fixed": null, "loaded": true, "offline": false, "default": true,
            "settings": {}, "aliases": []}]),
    );
    director_up(&ui);
    settle("the infos", || {
        !ui.ai.local.director.infos.borrow().is_empty()
    });
    spin();
    let (heading, body, boxed) =
        crate::local_ai_page::engine_dialog_lines(&ui.ai.local, EngineId::Maya);
    assert_eq!(heading, "Remove Project Maya?");
    assert_eq!(
        body,
        "It's taken out of the system at the next rebuild, which starts now. \
         qwen4-35b-a3b-q4 is loaded now: it's unloaded first. \
         Its model (31 GB) stays on the drive unless you choose to delete it below. \
         Maya's models can be deleted only while Maya is installed. \
         qwen4-35b-a3b-q4 is your default: choose another after this."
    );
    assert_eq!(boxed.as_deref(), Some("Also delete its model (31 GB)"));
    let maya = engine_row(&ui, EngineId::Maya);
    find_button(maya.upcast_ref(), "agent-local-remove-engine-maya")
        .unwrap()
        .emit_clicked();
    let (d, check) = ui.ai.local.engine_dialog.borrow().clone().unwrap();
    let check = check.expect("Maya's box");
    assert!(!check.is_active(), "off by default");
    check.set_active(true);
    d.emit_by_name::<()>("response", &[&"remove"]);
    let outcome = finish(&ui);
    assert!(outcome.ok, "{outcome:?}");
    settle("removed", || {
        ui.ai.local.last_note.borrow().as_str() == "Project Maya is removed."
    });
    let rec = gimbal_ai::sys::Recorded::new(&dir.join("ai-rec"));
    let calls = rec.calls();
    assert!(
        calls.contains(&"run gimbal-maya delete maya-qwen4-fitq-4.0bpw".to_string()),
        "{calls:?}"
    );
    assert!(gm_system::installed(&dir).unwrap().recipes.is_empty());
    let dcalls = fake.calls();
    assert!(
        dcalls.contains(&r#"unload {"name":"qwen4-35b-a3b-q4"}"#.to_string()),
        "{dcalls:?}"
    );
    settle("the default cleared", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("settings.set") && c.contains(r#""default_model":null"#))
    });
}

/// AI8e F6: where an engine Gimbal didn't install came from, in words.
#[test]
fn engines_from_outside_say_where_they_came_from() {
    use crate::local_ai_page::outside_words;
    let home = std::path::Path::new("/home/p");
    assert_eq!(
        outside_words(
            Some(std::path::Path::new("/run/current-system/sw/bin/ollama")),
            home
        ),
        " · Installed in the system's own settings, not through Gimbal: remove it there"
    );
    assert_eq!(
        outside_words(
            Some(std::path::Path::new("/home/p/.local/bin/ollama")),
            home
        ),
        " · Installed outside Gimbal (~/.local/bin/ollama): remove it the way it was installed"
    );
    assert_eq!(
        outside_words(None, home),
        " · Installed outside Gimbal: remove it the way it was installed"
    );
}

// ------------------------------------------------- AI5 other apps & devices

fn ai5_ui(name: &str) -> (Rc<Ui>, PathBuf, FakeDirector) {
    let (ui, _, dir) = window_with_apps_then(name, "no-device\n", local_ai_fixture);
    let fake = fake_director(&dir);
    open_local(&ui);
    fake.set("models", infos_for(&ui));
    director_up(&ui);
    (ui, dir, fake)
}

fn tailnet_set_calls(fake: &FakeDirector, on: bool, key: Option<&str>) -> bool {
    fake.calls().iter().any(|c| {
        let Some(rest) = c.strip_prefix("tailnet.set ") else {
            return false;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(rest) else {
            return false;
        };
        v["on"].as_bool() == Some(on) && key.is_none_or(|k| v["key"].as_str() == Some(k))
    })
}

fn tailnet_set_found_calls(fake: &FakeDirector, on: bool, found_tools: bool) -> bool {
    fake.calls().iter().any(|c| {
        let Some(rest) = c.strip_prefix("tailnet.set ") else {
            return false;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(rest) else {
            return false;
        };
        v["on"].as_bool() == Some(on) && v["found_tools"].as_bool() == Some(found_tools)
    })
}

#[gtk::test]
fn the_other_devices_group_has_its_rows() {
    let (ui, _dir, _fake) = ai5_ui("ai5-rows");
    let d = &ui.ai.local.devices;
    assert_eq!(
        d.group.title().to_string(),
        "Use from other apps and devices"
    );
    assert_eq!(
        d.local_address.subtitle().unwrap(),
        "http://127.0.0.1:13300/v1"
    );
    assert_eq!(
        d.local_tools.subtitle().unwrap(),
        "http://127.0.0.1:13300/mcp"
    );
    assert_eq!(d.tailnet_switch.title(), "Use from my other devices");
    assert_eq!(
        d.tailnet_switch.subtitle().unwrap(),
        crate::other_devices::TAILNET_SUBTITLE
    );
    assert!(!d.tailnet_address.is_visible());
    assert!(!d.tailnet_tools.is_visible());
    assert!(!d.found_tools.is_visible());
    assert_eq!(d.found_tools.title(), "Share tools found on this computer");
    assert_eq!(
        d.found_tools.subtitle().unwrap(),
        crate::other_devices::FOUND_TOOLS_SUBTITLE
    );
    assert!(!d.let_others.is_visible());
    assert!(!d.key_row.is_visible());
    assert!(!d.problem.is_visible());
    assert_eq!(d.app_rows.len(), 3);
    for r in &d.app_rows {
        assert!(!r.title.is_empty());
        assert_eq!(r.row.subtitle().as_deref(), Some("Not connected"));
        assert!(r.connect.is_visible());
        assert!(!r.update.is_visible());
        assert!(!r.disconnect.is_visible());
    }
    assert_eq!(d.other_row.title(), "Other apps and phones");
    assert_eq!(
        d.other_row.subtitle().unwrap(),
        crate::other_devices::OTHER_APPS_SUBTITLE
    );
    // Every new widget's name is agent-… and under Local AI's agent-local-.
    let mut ws = Vec::new();
    all_widgets(d.group.upcast_ref(), &mut ws);
    for w in ws.iter().filter(|w| w.widget_name().starts_with("agent-")) {
        assert!(
            w.widget_name().starts_with("agent-local-other"),
            "{}",
            w.widget_name()
        );
    }
}

#[gtk::test]
fn the_other_devices_switch_and_its_problem_line() {
    let (ui, _dir, fake) = ai5_ui("ai5-switch");
    let d = &ui.ai.local.devices;
    d.tailnet_switch.set_active(true);
    settle("tailnet on", || {
        tailnet_set_calls(&fake, true, Some("keep"))
    });
    settle("the address", || d.tailnet_address.is_visible());
    assert!(d.tailnet_switch.is_active());
    assert_eq!(
        d.tailnet_address.subtitle().unwrap(),
        "https://desktop.example.ts.net/v1"
    );
    assert_eq!(
        d.tailnet_tools.subtitle().unwrap(),
        "https://desktop.example.ts.net/mcp"
    );
    assert!(d.let_others.is_visible() && !d.let_others.is_active());
    assert!(d.found_tools.is_visible() && d.found_tools.is_active());
    assert!(!d.key_row.is_visible());
    // Show QR code: the address only, never a key.
    d.show_qr.emit_clicked();
    settle("the QR dialog", || d.qr_dialog.borrow().is_some());
    assert_eq!(
        d.qr_text.borrow().clone().as_deref(),
        Some("https://desktop.example.ts.net/v1")
    );
    let dlg = d.qr_dialog.borrow().clone().unwrap();
    let extra = dlg.extra_child().unwrap();
    assert!(find_widget(extra.upcast_ref(), "agent-local-other-qr-image").is_some());
    let addr = find_widget(extra.upcast_ref(), "agent-local-other-qr-address")
        .unwrap()
        .downcast::<gtk::Label>()
        .unwrap();
    assert_eq!(addr.label(), "https://desktop.example.ts.net/v1");
    assert!(!addr.label().contains("gai-"));
    alert_respond(&dlg, "close");

    // A problem turns the switch back off and shows its line.
    d.tailnet_switch.set_active(false);
    settle("off", || tailnet_set_calls(&fake, false, Some("off")));
    settle("switch off drawn", || {
        !d.tailnet_switch.is_active() && !d.tailnet_address.is_visible()
    });
    fake.set(
        "tailnet",
        serde_json::json!({"on": false, "address": null, "key": false, "problem": null,
            "fail_on": "Sign in to Tailscale first (Settings → Network → Tailscale)."}),
    );
    d.tailnet_switch.set_active(true);
    settle("the problem", || d.problem.is_visible());
    assert!(!d.tailnet_switch.is_active());
    assert!(
        d.problem.label().contains("Sign in to Tailscale first"),
        "{}",
        d.problem.label()
    );
    assert!(!d.tailnet_address.is_visible());
}

#[gtk::test]
fn the_found_tools_switch_shows_with_the_door_and_sends_found_tools() {
    let (ui, _dir, fake) = ai5_ui("ai5-found-tools");
    let d = &ui.ai.local.devices;
    assert!(!d.found_tools.is_visible());
    d.tailnet_switch.set_active(true);
    settle("tailnet on", || d.tailnet_address.is_visible());
    settle("found tools shown", || d.found_tools.is_visible());
    assert!(d.found_tools.is_active());
    d.found_tools.set_active(false);
    settle("found tools off sent", || {
        tailnet_set_found_calls(&fake, true, false) && !d.busy.get()
    });
    assert!(d.found_tools.is_visible());
    assert!(!d.found_tools.is_active());
    d.found_tools.set_active(true);
    settle("found tools on sent", || {
        tailnet_set_found_calls(&fake, true, true) && !d.busy.get()
    });
    assert!(d.found_tools.is_active());
    d.tailnet_switch.set_active(false);
    settle("door off", || !d.tailnet_address.is_visible());
    assert!(!d.found_tools.is_visible());
}

#[gtk::test]
fn the_found_tools_switch_does_not_show_with_ai_off() {
    let (ui, _, _) = window_with_apps("ai5-found-off", "no-device\n");
    let d = &ui.ai.local.devices;
    assert!(!d.found_tools.is_visible());
    assert!(!d.found_tools.is_mapped());
}

#[gtk::test]
fn the_key_is_shown_new_and_deleted_with_the_switch() {
    let (ui, dir, fake) = ai5_ui("ai5-key");
    let d = &ui.ai.local.devices;
    let key_file = dir.join("keys/tailnet");
    d.tailnet_switch.set_active(true);
    settle("tailnet on", || d.tailnet_address.is_visible());
    d.let_others.set_active(true);
    settle("the key file", || key_file.exists());
    let key = std::fs::read_to_string(&key_file).unwrap();
    assert!(key.starts_with("gai-"), "{key}");
    settle("key row shown", || d.key_row.is_visible());
    settle("key loaded", || {
        d.key_row.subtitle().as_deref() == Some(key.as_str())
    });
    assert!(
        tailnet_set_calls(&fake, true, Some(&gm_core::other_apps::sha256_hex(&key))),
        "{:?}",
        fake.calls()
    );
    // New key replaces it.
    let n_before = fake.calls().len();
    d.new_key.emit_clicked();
    settle("the new key", || {
        std::fs::read_to_string(&key_file).unwrap_or_default() != key
    });
    let key2 = std::fs::read_to_string(&key_file).unwrap();
    assert_ne!(key, key2);
    settle("key row new", || {
        d.key_row.subtitle().as_deref() == Some(key2.as_str())
    });
    assert!(
        fake.calls()[n_before..]
            .iter()
            .any(|c| c.contains(&gm_core::other_apps::sha256_hex(&key2))),
        "{:?}",
        &fake.calls()[n_before..]
    );
    // Turning "Also let others" off deletes it.
    d.let_others.set_active(false);
    settle("key deleted", || !key_file.exists());
    settle("key row hidden", || !d.key_row.is_visible());
    assert!(
        tailnet_set_calls(&fake, true, Some("off")),
        "{:?}",
        fake.calls()
    );
    // And the main switch off deletes one too.
    d.let_others.set_active(true);
    settle("the key file again", || key_file.exists());
    settle("key row shown again", || d.key_row.is_visible());
    d.tailnet_switch.set_active(false);
    settle("key deleted with off", || !key_file.exists());
}

#[gtk::test]
fn connect_dialogs_show_each_apps_lines() {
    let (ui, dir, _fake) = ai5_ui("ai5-connect-dialogs");
    let home = dir.join("ai-home");
    let oc = home.join(".config/opencode/opencode.json");
    std::fs::create_dir_all(oc.parent().unwrap()).unwrap();
    std::fs::write(
        &oc,
        "{\n  \"provider\": {\n    \"maya\": {\n      \"options\": {\n        \"baseURL\": \"http://127.0.0.1:8080/v1\"\n      }\n    }\n  }\n}\n",
    )
    .unwrap();
    let claude = home.join(".claude.json");
    std::fs::write(&claude, "{\n  \"mcpServers\": {}\n}\n").unwrap();
    let hermes = home.join(".hermes/config.yaml");
    std::fs::create_dir_all(hermes.parent().unwrap()).unwrap();
    std::fs::write(&hermes, "providers: {}\n# keep me\n").unwrap();
    let d = &ui.ai.local.devices;

    // OpenCode: provider.local with its models (the projector gets attachment)
    // plus mcp.gimbal, the path, the backup note and Maya's line.
    d.app_rows[0].connect.emit_clicked();
    settle("OpenCode dialog", || d.connect_dialog.borrow().is_some());
    let dlg0 = {
        let cd = d.connect_dialog.borrow();
        let cd = cd.as_ref().unwrap();
        assert_eq!(cd.app, "opencode");
        assert_eq!(cd.base_url, "http://127.0.0.1:13300/v1");
        assert_eq!(cd.tools_url, "http://127.0.0.1:13300/mcp/opencode");
        assert!(!cd.models.is_empty());
        assert!(cd.env.home.ends_with("ai-home"));
        assert_eq!(cd.preview.lines, cd.lines.label());
        assert!(cd.preview.lines.contains("\"local\": {"));
        assert!(cd.preview.lines.contains("Local AI (Gimbal)"));
        assert!(cd.preview.lines.contains("http://127.0.0.1:13300/v1"));
        assert!(cd.preview.lines.contains("gemma-4-e4b-q4"));
        assert!(cd.preview.lines.contains("\"attachment\": true"));
        assert!(cd.preview.lines.contains("\"gimbal\": {"));
        assert!(
            cd.preview
                .lines
                .contains("http://127.0.0.1:13300/mcp/opencode")
        );
        assert!(
            cd.preview
                .path_text
                .ends_with(".config/opencode/opencode.json"),
            "{}",
            cd.preview.path_text
        );
        assert!(
            cd.preview
                .note
                .starts_with("A copy of the file is kept as opencode.json.gimbal-")
        );
        assert!(
            cd.preview.extra_line.as_deref().unwrap().contains("maya"),
            "{:?}",
            cd.preview.extra_line
        );
        let extra = cd.dialog.extra_child().unwrap();
        let lines = find_widget(extra.upcast_ref(), "agent-connect-lines")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert_eq!(lines.label(), cd.preview.lines);
        assert!(find_widget(extra.upcast_ref(), "agent-connect-path").is_some());
        cd.dialog.clone()
    };
    alert_respond(&dlg0, "cancel");
    settle("dialog gone", || d.connect_dialog.borrow().is_none());

    // Claude Code: tools only, and the Anthropic note.
    d.app_rows[1].connect.emit_clicked();
    settle("Claude dialog", || d.connect_dialog.borrow().is_some());
    let dlg1 = {
        let cd = d.connect_dialog.borrow();
        let cd = cd.as_ref().unwrap();
        assert_eq!(
            cd.preview.lines,
            "claude mcp add --scope user --transport http gimbal http://127.0.0.1:13300/mcp/claude-code"
        );
        assert!(
            cd.preview
                .extra_line
                .as_deref()
                .unwrap()
                .contains("Anthropic's API")
        );
        cd.dialog.clone()
    };
    alert_respond(&dlg1, "cancel");
    settle("dialog gone 2", || d.connect_dialog.borrow().is_none());

    // Hermes: its commands, and the web-tools box off by default.
    d.app_rows[2].connect.emit_clicked();
    settle("Hermes dialog", || d.connect_dialog.borrow().is_some());
    let dlg2 = {
        let cd = d.connect_dialog.borrow();
        let cd = cd.as_ref().unwrap();
        assert!(
            cd.preview
                .lines
                .contains("hermes config set providers.local.base_url http://127.0.0.1:13300/v1")
        );
        assert!(cd.preview.lines.contains("providers.local.name"));
        assert!(
            cd.preview
                .lines
                .contains("hermes mcp add gimbal --url http://127.0.0.1:13300/mcp/hermes")
        );
        assert!(!cd.preview.lines.contains("disabled_toolsets"));
        let check = cd.web_off.clone().unwrap();
        assert!(!check.is_active());
        check.set_active(true);
        settle("web off line", || {
            cd.lines.label().contains("disabled_toolsets")
        });
        assert!(cd.lines.label().contains("web"));
        cd.dialog.clone()
    };
    alert_respond(&dlg2, "cancel");
}

#[gtk::test]
fn opencode_connects_updates_hand_edits_and_disconnects() {
    let (ui, dir, fake) = ai5_ui("ai5-connect-flow");
    let home = dir.join("ai-home");
    let oc = home.join(".config/opencode/opencode.json");
    std::fs::create_dir_all(oc.parent().unwrap()).unwrap();
    let original = "{\n  \"provider\": {\n    \"maya\": {\n      \"options\": {\n        \"baseURL\": \"http://127.0.0.1:8080/v1\"\n      }\n    }\n  }\n}\n";
    std::fs::write(&oc, original).unwrap();
    let d = &ui.ai.local.devices;
    d.app_rows[0].connect.emit_clicked();
    settle("OpenCode dialog", || d.connect_dialog.borrow().is_some());
    let dlg = d.connect_dialog.borrow().as_ref().unwrap().dialog.clone();
    alert_respond(&dlg, "connect");
    settle("connected file", || {
        std::fs::read_to_string(&oc)
            .unwrap_or_default()
            .contains("Local AI (Gimbal)")
    });
    settle("row connected", || {
        d.app_rows[0]
            .row
            .subtitle()
            .unwrap_or_default()
            .starts_with("Connected")
    });
    let text = std::fs::read_to_string(&oc).unwrap();
    assert!(text.contains("http://127.0.0.1:8080/v1"));
    assert!(
        std::fs::read_to_string(home.join(".config/gimbal-ai/connected.json"))
            .unwrap_or_default()
            .contains("\"opencode\"")
    );
    let log_path = ui.ai.local.backend.dirs().log();
    settle("connect logged", || {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .contains("\tevent\tconnect\tapp=opencode\taction=connect\tbackup=")
    });
    let log = std::fs::read_to_string(&log_path).unwrap_or_default();
    assert!(log.contains(".gimbal-"), "{log}");
    assert!(d.app_rows[0].disconnect.is_visible());

    // New models in the director: OpenCode's list is out of date.
    let mut models = infos_for(&ui).as_array().unwrap().clone();
    let mut extra = models[0].clone();
    extra["name"] = serde_json::json!("extra-q4");
    extra["key"] = serde_json::json!("path:/tmp/extra.gguf");
    extra["title"] = serde_json::json!("Extra");
    extra["context"] = serde_json::json!(4096);
    extra["projector"] = serde_json::json!(false);
    models.push(extra);
    fake.set("models", serde_json::Value::Array(models));
    director_up(&ui);
    settle("out of date", || {
        d.app_rows[0]
            .row
            .subtitle()
            .unwrap_or_default()
            .starts_with("OpenCode's list is out of date:")
    });
    assert!(d.app_rows[0].update.is_visible());
    let sub = d.app_rows[0].row.subtitle().unwrap().to_string();
    assert!(sub.contains("added"), "{sub}");
    d.app_rows[0].update.emit_clicked();
    settle("update dialog", || d.update_dialog.borrow().is_some());
    let dlg = {
        let ud = d.update_dialog.borrow();
        let ud = ud.as_ref().unwrap();
        assert_eq!(ud.base_url, "http://127.0.0.1:13300/v1");
        assert_eq!(ud.tools_url, "http://127.0.0.1:13300/mcp/opencode");
        assert!(!ud.models.is_empty());
        assert!(ud.env.home.ends_with("ai-home"));
        assert!(
            ud.changes_line.contains("model added"),
            "{}",
            ud.changes_line
        );
        assert!(!ud.hand_edited);
        assert!(ud.new_text.contains("extra-q4"));
        ud.dialog.clone()
    };
    alert_respond(&dlg, "update");
    settle("updated file", || {
        std::fs::read_to_string(&oc)
            .unwrap_or_default()
            .contains("extra-q4")
    });
    let log_path = ui.ai.local.backend.dirs().log();
    settle("update logged", || {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .contains("app=opencode\taction=update\tbackup=")
    });

    // A hand edit is shown with what Gimbal will write, and asked about.
    let edited = std::fs::read_to_string(&oc)
        .unwrap()
        .replace("Local AI (Gimbal)", "Mine");
    std::fs::write(&oc, edited).unwrap();
    let mut models2 = infos_for(&ui).as_array().unwrap().clone();
    let mut extra2 = models2[0].clone();
    extra2["name"] = serde_json::json!("extra2-q4");
    extra2["key"] = serde_json::json!("path:/tmp/extra2.gguf");
    extra2["title"] = serde_json::json!("Extra 2");
    extra2["projector"] = serde_json::json!(false);
    models2.push(extra2);
    fake.set("models", serde_json::Value::Array(models2));
    director_up(&ui);
    settle("out of date again", || d.app_rows[0].update.is_visible());
    d.app_rows[0].update.emit_clicked();
    settle("update hand edited", || d.update_dialog.borrow().is_some());
    let dlg = {
        let ud = d.update_dialog.borrow();
        let ud = ud.as_ref().unwrap();
        assert!(ud.hand_edited);
        assert!(ud.current_text.as_deref().unwrap().contains("Mine"));
        assert!(ud.new_text.contains("Local AI (Gimbal)"));
        assert!(ud.dialog.body().contains("by hand"), "{}", ud.dialog.body());
        assert_eq!(ud.dialog.default_response().as_deref(), Some("cancel"));
        ud.dialog.clone()
    };
    alert_respond(&dlg, "update");
    settle("hand edit replaced", || {
        std::fs::read_to_string(&oc)
            .unwrap_or_default()
            .contains("Local AI (Gimbal)")
    });

    // Disconnect shows what goes and takes out only Gimbal's entries.
    d.app_rows[0].disconnect.emit_clicked();
    settle("disconnect dialog", || {
        d.disconnect_dialog.borrow().is_some()
    });
    let dlg = {
        let dd = d.disconnect_dialog.borrow();
        let dd = dd.as_ref().unwrap();
        assert_eq!(dd.app, "opencode");
        assert!(dd.env.home.ends_with("ai-home"));
        let extra = dd.dialog.extra_child().unwrap();
        let lines = find_widget(extra.upcast_ref(), "agent-disconnect-lines")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert!(
            lines.label().contains("Local AI (Gimbal)"),
            "{}",
            lines.label()
        );
        dd.dialog.clone()
    };
    alert_respond(&dlg, "disconnect");
    settle("disconnected", || {
        !std::fs::read_to_string(&oc)
            .unwrap_or_default()
            .contains("Local AI (Gimbal)")
    });
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&oc).unwrap()).unwrap();
    assert!(v.pointer("/provider/local").is_none());
    assert!(v.pointer("/mcp/servers/gimbal").is_none());
    assert_eq!(
        v.pointer("/provider/maya/options/baseURL")
            .and_then(|x| x.as_str()),
        Some("http://127.0.0.1:8080/v1")
    );
    settle("disconnect logged", || {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .contains("app=opencode\taction=disconnect\tbackup=")
    });
    settle("row disconnected", || {
        d.app_rows[0].row.subtitle().as_deref() == Some("Not connected")
    });
}

#[gtk::test]
fn opencode_fallback_shows_the_block_with_copy() {
    let (ui, dir, _fake) = ai5_ui("ai5-fallback");
    let home = dir.join("ai-home");
    let oc = home.join(".config/opencode/opencode.json");
    std::fs::create_dir_all(oc.parent().unwrap()).unwrap();
    let commented = "{\n  // my comment\n  \"provider\": {}\n}\n";
    std::fs::write(&oc, commented).unwrap();
    let d = &ui.ai.local.devices;
    d.app_rows[0].connect.emit_clicked();
    settle("fallback dialog", || d.connect_dialog.borrow().is_some());
    let dlg = {
        let cd = d.connect_dialog.borrow();
        let cd = cd.as_ref().unwrap();
        assert!(cd.preview.fallback);
        assert_eq!(cd.preview.note, "Nothing will be written.");
        assert!(cd.preview.lines.contains("Local AI (Gimbal)"));
        assert_eq!(cd.dialog.response_label("copy"), "Copy");
        assert!(cd.dialog.has_response("close"));
        cd.dialog.clone()
    };
    alert_respond(&dlg, "copy");
    alert_respond(&dlg, "close");
    settle("closed", || d.connect_dialog.borrow().is_none());
    assert_eq!(std::fs::read_to_string(&oc).unwrap(), commented);
}

#[gtk::test]
fn tools_connect_opens_the_same_dialog() {
    let (ui, _dir, _fake) = ai5_ui("ai5-tools-connect");
    open_tools(&ui);
    let b = tools_button(&ui, "agent-tools-how-opencode");
    assert_eq!(b.label().as_deref(), Some("Connect…"));
    b.emit_clicked();
    settle("connect dialog from Tools", || {
        ui.ai.local.devices.connect_dialog.borrow().is_some()
    });
    let dlg = {
        let cd = ui.ai.local.devices.connect_dialog.borrow();
        assert_eq!(
            cd.as_ref().unwrap().dialog.heading().as_deref(),
            Some("Connect OpenCode")
        );
        cd.as_ref().unwrap().dialog.clone()
    };
    alert_respond(&dlg, "cancel");
}

// ------------------------------------------------------------- AI6 + AI7

/// The director's `recommend` answer for a faked computer.
fn rec_for(
    ram_gb: u64,
    cards: &[u64],
    battery: bool,
    old: bool,
    installed: Option<&str>,
) -> serde_json::Value {
    use gimbal_ai::recommend::{self as r, Card, Computer, Table};
    let t = Table::shipped();
    let pc = Computer {
        ram_mib: ram_gb * 1024,
        cards: cards
            .iter()
            .enumerate()
            .map(|(i, g)| Card {
                total_mib: g * 1024,
                display: i == 0,
            })
            .collect(),
        cpu: "Test".into(),
        cores: 8,
        avx2: true,
        on_battery: Some(battery),
    };
    let today = r::days_of(&t.date).unwrap() + if old { 400 } else { 0 };
    let mut rec = r::choose(&t, &pc, today);
    rec.installed = installed.map(str::to_string);
    serde_json::json!({ "recommendation": rec, "computer": pc, "hidden": false })
}

fn ai6_ui(name: &str) -> (Rc<Ui>, PathBuf, FakeDirector) {
    let (ui, _, dir) = window_with_apps_then(name, "no-device\n", |d| {
        local_ai_fixture(d);
        std::fs::write(d.join("maya-lsblk.json"), MAYA_LSBLK).unwrap();
    });
    let fake = fake_director(&dir);
    fake.set("recommend", rec_for(16, &[8], false, false, None));
    open_local(&ui);
    fake.set("models", infos_for(&ui));
    director_up(&ui);
    (ui, dir, fake)
}

/// AI6: one card for the tier this computer is in: the pick, its download,
/// what to expect and what Gimbal read; tier 0 puts online first, with
/// "Best plugged in" and "Newer models may exist"; an installed pick has
/// Load now and Set as default; Hide and Show again.
#[gtk::test]
fn the_recommended_card_by_tier() {
    let (ui, _dir, fake) = ai6_ui("ai6-card");
    let i = &ui.ai.local.install;
    settle("the card", || i.card_group.is_visible());
    assert_eq!(i.card_row.title(), "Gemma 4 12B · 4-bit");
    assert!(
        i.card_row
            .subtitle()
            .unwrap()
            .starts_with("Download: 7.0 GB")
    );
    assert_eq!(
        i.card_why.label(),
        "Gimbal read: 16 GB of memory and an 8 GB graphics card."
    );
    assert!(
        i.card_expect
            .label()
            .starts_with("Smarter than the small models.")
    );
    assert!(i.card_install.is_visible() && !i.card_load.is_visible());
    assert_eq!(i.card_install.label().unwrap(), "Install");
    // Tier 0 on battery with an old table.
    fake.set("recommend", rec_for(8, &[], true, true, None));
    crate::local_ai_install::refresh(&ui.ai.local);
    settle("tier 0", || i.card_row.title().contains("E2B"));
    assert_eq!(
        i.card_group.description().unwrap(),
        "An online provider in Assistant will work much better on this computer."
    );
    assert_eq!(i.card_install.label().unwrap(), "Try a small model anyway");
    let sub = i.card_row.subtitle().unwrap();
    assert!(
        sub.contains("Best plugged in.") && sub.contains("Newer models may exist."),
        "{sub}"
    );
    // A Maya tier.
    fake.set("recommend", rec_for(123, &[20, 20], false, false, None));
    crate::local_ai_install::refresh(&ui.ai.local);
    settle("tier 5b", || i.card_row.title().contains("Qwen4"));
    assert!(i.card_row.subtitle().unwrap().contains("Project Maya"));
    // Installed: Load now and Set as default instead of Install.
    fake.set(
        "recommend",
        rec_for(16, &[8], false, false, Some("gemma-4-e4b-q4")),
    );
    crate::local_ai_install::refresh(&ui.ai.local);
    settle("installed", || i.card_load.is_visible());
    assert!(!i.card_install.is_visible() && i.card_default.is_visible());
    assert!(i.card_row.subtitle().unwrap().starts_with("Installed"));
    i.card_default.emit_clicked();
    settle("set as default", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("settings.set") && c.contains("gemma-4-e4b-q4"))
    });
    // Hide, then Show again from Advanced.
    i.card_hide.emit_clicked();
    assert!(!i.card_group.is_visible() && i.show_again.is_visible());
    settle("hidden is saved", || {
        fake.calls()
            .iter()
            .any(|c| c.contains("\"hide_recommendation\":true"))
    });
    i.show_again.emit_by_name::<()>("activated", &[]);
    assert!(i.card_group.is_visible() && !i.show_again.is_visible());
}

/// AI6: the card's Install asks AI-D12's drive and folder, then starts the
/// pick's exact download with its starting context.
#[gtk::test]
fn install_the_pick_asks_the_drive_then_downloads() {
    let (ui, _dir, fake) = ai6_ui("ai6-install");
    let i = &ui.ai.local.install;
    settle("the card", || i.card_group.is_visible());
    i.card_install.emit_clicked();
    settle("the drive question", || i.question.borrow().is_some());
    let q = i.question.borrow().clone().unwrap();
    assert_eq!(
        q.dialog.heading().unwrap(),
        "Where should the model go? It needs 7.0 GB."
    );
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the download", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download "))
    });
    let call = fake
        .calls()
        .into_iter()
        .find(|c| c.starts_with("models.download "))
        .unwrap();
    assert!(
        call.contains("google/gemma-4-12B-it-qat-q4_0-gguf"),
        "{call}"
    );
    assert!(call.contains("29d097773436b69ff9feafd636ab4cf873786537"));
    assert!(call.contains("\"context\":8192"));
    assert!(call.contains("Gemma 4 12B · 4-bit"));
}

fn hf_answer(gated: Option<&str>, safetensors: bool) -> serde_json::Value {
    let mut rows = vec![
        serde_json::json!({"id": "m-Q4_K_M", "kind": "gguf", "quant": "Q4_K_M", "bits": 4,
            "files": [{"path": "m-Q4_K_M.gguf", "bytes": 5_000_000_000u64}, {"path": "mmproj-F16.gguf", "bytes": 500_000_000u64}],
            "bytes": 5_500_000_000u64, "mmproj": true, "fit": "gpu", "fit_words": "fits on your graphics card"}),
        serde_json::json!({"id": "m-Q8_0", "kind": "gguf", "quant": "Q8_0", "bits": 8,
            "files": [{"path": "m-Q8_0.gguf", "bytes": 40_000_000_000u64}],
            "bytes": 40_000_000_000u64, "mmproj": false, "fit": "no",
            "fit_words": "doesn't fit: would be very slow, from the drive"}),
    ];
    if safetensors {
        rows = vec![
            serde_json::json!({"id": "safetensors", "kind": "safetensors", "quant": "", "bits": null,
            "files": [{"path": "model.safetensors", "bytes": 1_000_000_000u64}], "bytes": 1_000_000_000u64,
            "mmproj": false, "fit": "gpu", "fit_words": "fits on your graphics card",
            "blocked": "This repo has no GGUF files, so it needs vLLM, which isn't installed. Look for a GGUF version of this model."}),
        ];
    }
    let mut v = serde_json::json!({"repo": "acme/m-GGUF", "revision": "c0ffee", "gated": gated.is_some(),
        "rows": rows, "engine_hint": "llama-cpp"});
    if let Some(a) = gated {
        v["access"] = serde_json::json!(a);
    }
    v
}

/// AI7: Install a model…: a pasted name, the rows with their size and fit,
/// the best fit chosen, then the drive and the download; a gated repo
/// takes a read token into the keyring and is read again; a safetensors
/// repo without vLLM can't be picked; a bad link and a Hub that doesn't
/// answer are said in words.
#[gtk::test]
fn install_a_model_rows_tokens_and_download() {
    let (ui, dir, fake) = ai6_ui("ai7-dialog");
    fake.set(
        "hf_repos",
        serde_json::json!({
            "acme/m-GGUF": hf_answer(None, false),
            "acme/gated": hf_answer(Some("needs_token"), false),
            "acme/full": hf_answer(None, true)
        }),
    );
    let page = ui.ai.local.clone();
    page.install
        .install_row
        .emit_by_name::<()>("activated", &[]);
    let d = page.install.dialog.borrow().clone().expect("the dialog");
    d.entry.set_text("not a link");
    d.look.emit_clicked();
    assert!(d.status.label().starts_with("Paste a Hugging Face link"));
    d.entry.set_text("acme/m-GGUF");
    d.look.emit_clicked();
    settle("the rows", || d.rows.borrow().len() == 2);
    let rows = d.rows.borrow().clone();
    assert_eq!(rows[0].1.words(), "4-bit (Q4_K_M), 5.5 GB");
    assert!(
        rows[0].0.is_active(),
        "the one that fits on the card is chosen"
    );
    assert!(d.download.is_sensitive());
    d.download.emit_clicked();
    settle("the drive question", || {
        page.install.question.borrow().is_some()
    });
    let q = page.install.question.borrow().clone().unwrap();
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the download", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download "))
    });
    let call = fake
        .calls()
        .into_iter()
        .find(|c| c.starts_with("models.download "))
        .unwrap();
    assert!(
        call.contains("\"revision\":\"c0ffee\"") && call.contains("mmproj-F16.gguf"),
        "{call}"
    );
    assert!(call.contains("m-GGUF · 4-bit (Q4_K_M)"));
    // A gated repo: the token field, Download off until it's readable.
    page.install
        .install_row
        .emit_by_name::<()>("activated", &[]);
    let d = page.install.dialog.borrow().clone().expect("the dialog");
    d.entry.set_text("acme/gated");
    d.look.emit_clicked();
    settle("the gated answer", || d.token_box.is_visible());
    assert!(
        d.token_line
            .label()
            .contains("needs a Hugging Face sign-in")
    );
    assert!(!d.download.is_sensitive());
    d.token.set_text("hf_test_token_123");
    d.token_save.emit_clicked();
    settle("read again", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("hf.repo") && c.contains("\"fresh\":true"))
    });
    assert_eq!(
        std::fs::read_to_string(dir.join("keyring/huggingface-HF_TOKEN")).unwrap(),
        "hf_test_token_123"
    );
    assert_eq!(d.token.text(), "", "the field is cleared");
    // Safetensors without vLLM: shown, not pickable.
    d.entry.set_text("acme/full");
    d.look.emit_clicked();
    settle("the full model", || {
        d.rows
            .borrow()
            .first()
            .is_some_and(|(_, r)| r.kind == "safetensors")
    });
    let (check, _) = d.rows.borrow()[0].clone();
    assert!(!check.is_sensitive() && !d.download.is_sensitive());
    // The Hub doesn't answer.
    d.entry.set_text("acme/nothing-here");
    d.look.emit_clicked();
    settle("the failure", || {
        d.status.label().starts_with("Hugging Face didn't answer")
    });
}

/// AI7b: a Maya tier's Install asks only Maya's folder, then starts Maya's
/// own setup as a director job with the pick's model and starting context;
/// an older gimbal-maya ("old") opens Maya's setup in a terminal as before.
#[gtk::test]
fn a_maya_pick_installs_through_mayas_own_setup_in_downloads() {
    let (ui, dir, fake) = ai6_ui("ai7b-maya");
    fake.set("recommend", rec_for(123, &[20, 20], false, false, None));
    let page = ui.ai.local.clone();
    crate::local_ai_install::refresh(&page);
    let i = &page.install;
    settle("tier 5b", || i.card_row.title().contains("Qwen4"));
    i.card_install.emit_clicked();
    settle("Maya's folder question", || i.question.borrow().is_some());
    let q = i.question.borrow().clone().unwrap();
    assert_eq!(
        q.dialog.heading().unwrap(),
        "Where should Maya keep its models?"
    );
    assert_eq!(
        q.dialog.body(),
        gm_core::maya_setup::EXPLAIN_PICK,
        "no promise of a size check that --yes skips"
    );
    assert!(
        q.dialog
            .response_label("use")
            .contains("Install Qwen4 35B-A3B"),
        "{}",
        q.dialog.response_label("use")
    );
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("Maya's job", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download.maya "))
    });
    let call = fake
        .calls()
        .into_iter()
        .find(|c| c.starts_with("models.download.maya "))
        .unwrap();
    assert!(call.contains("\"model\":\"qwen4\""), "{call}");
    assert!(call.contains("\"context\":65536"), "{call}");
    assert!(
        call.contains("Qwen4 35B-A3B · the version Maya picks for this computer"),
        "{call}"
    );
    assert!(maya_call_lines(&dir).is_empty(), "no terminal");
    settle("the note", || {
        page.last_note.borrow().starts_with("Downloading.")
    });
    // Running: the card gives way to Downloads.
    fake.set(
        "downloads",
        serde_json::json!([{"job": 7, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4",
            "title": "Qwen4 35B-A3B · the version Maya picks for this computer",
            "total": 0, "state": "running", "message": "=== Step 4: the engine ==="}]),
    );
    crate::local_ai_install::refresh(&page);
    settle("downloading", || {
        i.card_row.subtitle().unwrap().starts_with("Downloading")
    });
    assert!(!i.card_install.is_visible());
    // An older gimbal-maya: the terminal, with what to pick.
    fake.set("downloads", serde_json::json!([]));
    fake.set(
        "maya_error",
        serde_json::json!({"code": "old", "error": "This Gimbal OS can't …"}),
    );
    crate::local_ai_install::refresh(&page);
    settle("Install again", || i.card_install.is_visible());
    i.card_install.emit_clicked();
    settle("the question again", || i.question.borrow().is_some());
    let q = i.question.borrow().clone().unwrap();
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the terminal setup", || {
        maya_call_lines(&dir)
            .iter()
            .any(|l| l.starts_with("setup --models"))
    });
    settle("what to pick", || {
        page.last_note
            .borrow()
            .contains(crate::local_ai_install::MAYA_PICK)
    });
    // Another refusal is said as it is.
    fake.set(
        "maya_error",
        serde_json::json!({"code": "maya-running", "error": "Project Maya is running. Stop it first, then install."}),
    );
    i.card_install.emit_clicked();
    settle("the question", || i.question.borrow().is_some());
    let q = i.question.borrow().clone().unwrap();
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the refusal", || {
        page.last_note
            .borrow()
            .starts_with("Project Maya is running.")
    });
}

/// AI7b: the card's Install on a computer without Maya installs its recipe
/// first; the Store's question afterwards then starts Maya's setup in
/// Downloads, once. A Store install of Maya on its own keeps the terminal.
#[gtk::test]
fn the_card_s_maya_pick_carries_on_after_the_store_installs_maya() {
    let (ui, dir, fake) = ai6_ui("ai7b-recipe-first");
    let v = rec_for(123, &[20, 20], false, false, None);
    let rec: gimbal_ai::recommend::Recommendation =
        serde_json::from_value(v["recommendation"].clone()).unwrap();
    crate::local_ai_install::set_card_maya(&ui.ai.local, &rec.pick);
    let job = || crate::apps_page::Job::Recipe {
        id: "maya".into(),
        name: "Project Maya".into(),
        instead_of: String::new(),
        channel: gm_core::apps::Channel::Stable,
    };
    crate::apps_page::run(&ui.apps, job());
    assert!(finish(&ui).ok);
    settle("the drive question", || {
        ui.apps.maya_question.borrow().is_some()
    });
    let q = ui.apps.maya_question.borrow().clone().unwrap();
    assert_eq!(q.dialog.response_label("use"), "Install Qwen4 35B-A3B");
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("Maya's job", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download.maya ") && c.contains("\"qwen4\""))
    });
    assert!(
        !maya_call_lines(&dir).iter().any(|l| l.starts_with("setup")),
        "no terminal"
    );
    // Once only: the next install from the Store asks as before.
    crate::apps_page::run(&ui.apps, job());
    assert!(finish(&ui).ok);
    settle("the drive question", || {
        ui.apps.maya_question.borrow().is_some()
    });
    let q = ui.apps.maya_question.borrow().clone().unwrap();
    assert_eq!(q.dialog.response_label("use"), "Use this folder");
}

/// AI7b: Maya's job in Downloads: its newest line, a pulsing bar without
/// numbers, Maya's own numbers when it has them, Pause / Resume, Stop
/// (nothing deleted), and "Open Maya's setup" when it finished without a
/// model.
#[gtk::test]
fn mayas_job_in_downloads() {
    let (ui, dir, fake) = ai6_ui("ai7b-downloads");
    fake.set(
        "downloads",
        serde_json::json!([
            {"job": 7, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": "Qwen4 · Maya",
             "total": 0, "state": "running", "message": "=== Step 4: the engine ==="},
            {"job": 8, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": "Qwen4 · Maya",
             "total": 30_000_000_000u64, "bytes": 12_000_000_000u64, "state": "running",
             "message": "12.0 / 30.0 GB (40%) · 85 MB/s"},
            {"job": 9, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": "Qwen4 · Maya",
             "total": 0, "state": "paused"},
            {"job": 10, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": "Qwen4 · Maya",
             "total": 0, "state": "failed", "exit": 3, "folder": "/mnt/ssd/Models",
             "message": "Maya finished without setting up a model. Try again, or open Maya's setup."},
            {"job": 11, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": "Qwen4 · Maya",
             "total": 0, "state": "cancelled"}
        ]),
    );
    let page = ui.ai.local.clone();
    crate::local_ai_install::refresh_downloads(&page);
    settle("the rows", || page.install.job_rows.borrow().len() == 5);
    let rows = page.install.job_rows.borrow().clone();
    assert_eq!(rows[0].1.subtitle().unwrap(), "=== Step 4: the engine ===");
    assert_eq!(
        rows[1].1.subtitle().unwrap(),
        "12.0 / 30.0 GB (40%) · 85 MB/s"
    );
    assert_eq!(
        rows[2].1.subtitle().unwrap(),
        crate::local_ai_install::MAYA_PAUSED
    );
    assert!(
        rows[3]
            .1
            .subtitle()
            .unwrap()
            .starts_with("Maya finished without")
    );
    assert_eq!(
        rows[4].1.subtitle().unwrap(),
        crate::local_ai_install::MAYA_STOPPED
    );
    find_button(rows[0].1.upcast_ref(), "agent-local-ai-download-pause-7")
        .unwrap()
        .emit_clicked();
    find_button(rows[2].1.upcast_ref(), "agent-local-ai-download-resume-9")
        .unwrap()
        .emit_clicked();
    settle("pause and resume", || {
        let c = fake.calls();
        c.iter()
            .any(|c| c.starts_with("models.download.pause {\"job\":7}"))
            && c.iter()
                .any(|c| c.starts_with("models.download.resume {\"job\":9}"))
    });
    // Stop: Maya keeps its files.
    let stop = find_button(rows[0].1.upcast_ref(), "agent-local-ai-download-cancel-7").unwrap();
    assert_eq!(stop.label().unwrap(), "Stop");
    stop.emit_clicked();
    let (cd, id) = page
        .install
        .cancel_dialog
        .borrow()
        .clone()
        .expect("the question");
    assert_eq!(id, 7);
    assert_eq!(cd.heading().unwrap(), "Stop Maya's setup?");
    assert!(cd.body().contains("Maya keeps what it has downloaded"));
    cd.emit_by_name::<()>("response", &[&"cancel"]);
    settle("stopped", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download.cancel {\"job\":7}"))
    });
    // Finished without a model: Maya's own setup, in its folder.
    assert!(
        find_button(
            rows[1].1.upcast_ref(),
            "agent-local-ai-download-maya-setup-8"
        )
        .is_none()
    );
    find_button(
        rows[3].1.upcast_ref(),
        "agent-local-ai-download-maya-setup-10",
    )
    .unwrap()
    .emit_clicked();
    settle("the terminal setup", || {
        maya_call_lines(&dir)
            .iter()
            .any(|l| l == "setup --models /mnt/ssd/Models")
    });
}

/// AI7b's screenshots for the notes (run by hand on the private display:
/// `GM_SHOTS=DIR scripts/headless.sh cargo test -p gm-ui --bin
/// gimbal-manager -- --ignored ai7b_shots`).
#[gtk::test]
#[ignore]
fn ai7b_shots() {
    let Some(out) = std::env::var_os("GM_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let shot = |w: &gtk::Widget, name: &str| {
        settle("drawn", || w.width() > 0 && w.height() > 0);
        for _ in 0..20 {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(10));
        }
        let paintable = gtk::WidgetPaintable::new(Some(w));
        let snap = gtk::Snapshot::new();
        paintable.snapshot(&snap, w.width() as f64, w.height() as f64);
        let node = snap.to_node().expect("something drawn");
        let renderer = w.native().unwrap().renderer().unwrap();
        renderer
            .render_texture(&node, None)
            .save_to_png(out.join(name))
            .unwrap();
    };
    let (ui, _dir, fake) = ai6_ui("ai7b-shots");
    fake.set("recommend", rec_for(123, &[20, 20], false, false, None));
    let page = ui.ai.local.clone();
    crate::local_ai_install::refresh(&page);
    let i = &page.install;
    settle("tier 5b", || i.card_row.title().contains("Qwen4"));
    shot(i.card_group.upcast_ref(), "1-card-tier-5b.png");
    i.card_install.emit_clicked();
    settle("Maya's folder question", || i.question.borrow().is_some());
    let q = i.question.borrow().clone().unwrap();
    shot(q.dialog.upcast_ref(), "2-mayas-folder-question.png");
    q.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    let t = "Qwen4 35B-A3B · the version Maya picks for this computer";
    fake.set(
        "downloads",
        serde_json::json!([
            {"job": 1, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": t,
             "total": 30_000_000_000u64, "bytes": 12_000_000_000u64, "state": "running",
             "message": "12.0 / 30.0 GB (40%) · 850 MB/s · 0 h 04 min left · 4 files at once"},
            {"job": 2, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": t,
             "total": 0, "state": "running",
             "message": "building maya-qwen4moe: 100 of 300 files (33%), 1:02"},
            {"job": 3, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": t,
             "total": 0, "state": "paused"},
            {"job": 4, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": t,
             "total": 0, "state": "failed", "exit": 3, "folder": "/mnt/ssd/Models",
             "message": "Maya finished without setting up a model. Try again, or open Maya's setup."},
            {"job": 5, "kind": "maya", "maya_model": "qwen4", "repo": "maya:qwen4", "title": t,
             "total": 0, "state": "cancelled"}
        ]),
    );
    crate::local_ai_install::refresh(&page);
    settle("the rows", || page.install.job_rows.borrow().len() == 5);
    shot(i.downloads_group.upcast_ref(), "3-downloads.png");
    settle("the card follows", || {
        i.card_row
            .subtitle()
            .is_some_and(|s| s.starts_with("Downloading"))
    });
    shot(i.card_group.upcast_ref(), "4-card-while-downloading.png");
    find_button(
        page.install.job_rows.borrow()[0].1.upcast_ref(),
        "agent-local-ai-download-cancel-1",
    )
    .unwrap()
    .emit_clicked();
    let (cd, _) = page.install.cancel_dialog.borrow().clone().unwrap();
    shot(cd.upcast_ref(), "5-stop-question.png");
}

/// AI7: Downloads: progress in words, Pause, Resume, Try again, and
/// Cancel's question before anything is deleted.
#[gtk::test]
fn downloads_progress_pause_resume_and_cancel() {
    let (ui, _dir, fake) = ai6_ui("ai7-downloads");
    fake.set(
        "downloads",
        serde_json::json!([
            {"job": 1, "repo": "a/b", "title": "B · 4-bit", "total": 20_000_000_000u64,
             "bytes": 4_200_000_000u64, "speed": 85_000_000u64, "eta": 186, "state": "running"},
            {"job": 2, "repo": "a/c", "title": "C · 8-bit", "total": 10_000_000_000u64,
             "bytes": 1_000_000_000u64, "state": "paused"},
            {"job": 3, "repo": "a/d", "title": "D", "total": 1u64, "state": "failed",
             "message": "The download stopped making progress. Try again later."}
        ]),
    );
    let page = ui.ai.local.clone();
    crate::local_ai_install::refresh_downloads(&page);
    settle("the downloads", || {
        page.install.job_rows.borrow().len() == 3
    });
    assert!(page.install.downloads_group.is_visible());
    let rows = page.install.job_rows.borrow().clone();
    assert_eq!(
        rows[0].1.subtitle().unwrap(),
        "4.2 GB of 20 GB, 85 MB/s, about 4 minutes left"
    );
    assert_eq!(rows[1].1.subtitle().unwrap(), "Paused at 1.0 GB of 10 GB");
    assert!(rows[2].1.subtitle().unwrap().contains("making progress"));
    find_button(rows[0].1.upcast_ref(), "agent-local-ai-download-pause-1")
        .unwrap()
        .emit_clicked();
    find_button(rows[1].1.upcast_ref(), "agent-local-ai-download-resume-2")
        .unwrap()
        .emit_clicked();
    let again = find_button(rows[2].1.upcast_ref(), "agent-local-ai-download-resume-3").unwrap();
    assert_eq!(again.label().unwrap(), "Try again");
    settle("pause and resume", || {
        let c = fake.calls();
        c.iter()
            .any(|c| c.starts_with("models.download.pause {\"job\":1}"))
            && c.iter()
                .any(|c| c.starts_with("models.download.resume {\"job\":2}"))
    });
    find_button(rows[1].1.upcast_ref(), "agent-local-ai-download-cancel-2")
        .unwrap()
        .emit_clicked();
    let (cd, id) = page
        .install
        .cancel_dialog
        .borrow()
        .clone()
        .expect("the question");
    assert_eq!(id, 2);
    assert_eq!(cd.heading().unwrap(), "Stop and delete this download?");
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| c.starts_with("models.download.cancel"))
    );
    cd.emit_by_name::<()>("response", &[&"cancel"]);
    settle("cancel", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download.cancel {\"job\":2}"))
    });
    // Nothing downloading: the group goes.
    fake.set("downloads", serde_json::json!([]));
    crate::local_ai_install::refresh_downloads(&page);
    settle("no downloads", || {
        !page.install.downloads_group.is_visible()
    });
}

// ---- M46: the Library follows installs made outside the window -----------

/// Writes `name` in the Apps tab's folder the way gimbald does: a temporary
/// file renamed over it.
fn write_like_gimbald(dir: &std::path::Path, name: &str, text: &str) {
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, text).unwrap();
    std::fs::rename(&tmp, dir.join(name)).unwrap();
}

/// `apps.json` with these NixOS apps (attribute, name).
fn nix_apps(apps: &[(&str, &str)]) -> String {
    let list: Vec<String> = apps
        .iter()
        .map(|(attr, name)| {
            format!(r#"{{"attr":"{attr}","name":"{name}","version":"1.0","insteadOf":""}}"#)
        })
        .collect();
    format!(r#"{{"version":1,"nixpkgs":[{}]}}"#, list.join(","))
}

/// Runs the main loop for `d`, refreshing nothing itself.
fn run_for(d: Duration) {
    let ctx = glib::MainContext::default();
    let start = Instant::now();
    while start.elapsed() < d {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gtk::test]
fn an_install_and_a_remove_from_the_terminal_show_in_the_library() {
    let (ui, _, dir) = window_with_apps("m46-outside", "no-device\n");
    assert!(ui.apps.empty.is_visible());
    let before = ui.apps.watch.refreshes.get();

    write_like_gimbald(&dir, "apps.json", &nix_apps(&[("cowsay", "cowsay")]));
    settle("the outside install", || app_titles(&ui) == ["cowsay"]);
    assert!(!ui.apps.empty.is_visible());

    write_like_gimbald(
        &dir,
        "apps.json",
        &nix_apps(&[("cowsay", "cowsay"), ("winboat", "winboat")]),
    );
    settle("the second install", || {
        app_titles(&ui) == ["cowsay", "winboat"]
    });

    write_like_gimbald(&dir, "apps.json", &nix_apps(&[("winboat", "winboat")]));
    settle("the outside remove", || app_titles(&ui) == ["winboat"]);

    // gimbald removes the file when the last app goes.
    std::fs::remove_file(dir.join("apps.json")).unwrap();
    settle("the empty Library", || ui.apps.empty.is_visible());
    assert!(app_titles(&ui).is_empty());
    assert_eq!(ui.apps.watch.refreshes.get() - before, 4);

    // Other files in the folder are not the Library's.
    std::fs::write(dir.join("drives.json"), "{}").unwrap();
    std::fs::write(dir.join(".apps.json.tmp"), "half a file").unwrap();
    run_for(Duration::from_millis(1600));
    assert_eq!(ui.apps.watch.refreshes.get() - before, 4);
}

#[gtk::test]
fn an_outside_install_shows_only_once_its_job_has_worked() {
    use gm_system::JobSignal;
    let (ui, _, dir) = window_with_apps("m46-job", "no-device\n");
    let before = ui.apps.watch.refreshes.get();

    // gimbald writes the list, then builds: nothing shows while it builds.
    crate::apps_watch::job(&ui.apps, JobSignal::Running(7));
    write_like_gimbald(&dir, "apps.json", &nix_apps(&[("cowsay", "cowsay")]));
    run_for(Duration::from_millis(2500));
    assert!(app_titles(&ui).is_empty(), "not while the job runs");
    assert_eq!(ui.apps.watch.refreshes.get(), before);
    crate::apps_watch::job(&ui.apps, JobSignal::Running(7));
    crate::apps_watch::job(&ui.apps, JobSignal::Finished(7));
    settle("the install after its job", || {
        app_titles(&ui) == ["cowsay"]
    });
    assert_eq!(ui.apps.watch.refreshes.get() - before, 1);

    // A build that fails: gimbald puts the old list back. The app never
    // shows, and the list isn't read again (nothing differs).
    crate::apps_watch::job(&ui.apps, JobSignal::Running(8));
    let old = std::fs::read_to_string(dir.join("apps.json")).unwrap();
    write_like_gimbald(
        &dir,
        "apps.json",
        &nix_apps(&[("cowsay", "cowsay"), ("broken", "Broken")]),
    );
    run_for(Duration::from_millis(1500));
    write_like_gimbald(&dir, "apps.json", &old);
    crate::apps_watch::job(&ui.apps, JobSignal::Finished(8));
    run_for(Duration::from_millis(2500));
    assert_eq!(app_titles(&ui), ["cowsay"]);
    assert_eq!(ui.apps.watch.refreshes.get() - before, 1);

    // gimbald going away mid-job (it crashed): the change is read.
    crate::apps_watch::job(&ui.apps, JobSignal::Running(9));
    write_like_gimbald(&dir, "apps.json", &nix_apps(&[]));
    run_for(Duration::from_millis(1500));
    assert_eq!(app_titles(&ui), ["cowsay"]);
    crate::apps_watch::job(&ui.apps, JobSignal::Gone);
    settle("the list after gimbald went", || app_titles(&ui).is_empty());
}

#[gtk::test]
fn a_burst_of_changes_reads_the_list_once() {
    let (ui, _, dir) = window_with_apps("m46-burst", "no-device\n");
    let before = ui.apps.watch.refreshes.get();
    write_like_gimbald(&dir, "apps.json", &nix_apps(&[("a", "Aa")]));
    write_like_gimbald(&dir, "apps.json", &nix_apps(&[("a", "Aa"), ("b", "Bb")]));
    write_like_gimbald(
        &dir,
        "apps.json",
        &nix_apps(&[("a", "Aa"), ("b", "Bb"), ("c", "Cc")]),
    );
    settle("the burst", || app_titles(&ui) == ["Aa", "Bb", "Cc"]);
    run_for(Duration::from_millis(2000));
    assert_eq!(ui.apps.watch.refreshes.get() - before, 1);
}

#[gtk::test]
fn pins_and_holds_made_elsewhere_show_on_the_rows() {
    let (ui, _, dir) = window_with_apps("m46-pins", "no-device\n");
    write_like_gimbald(&dir, "apps.json", &nix_apps(&[("cowsay", "cowsay")]));
    settle("the app", || app_titles(&ui) == ["cowsay"]);

    // Another window turns cowsay's "Update automatically" off: it saves the
    // choice, then gimbald writes the pin.
    let mut choices = gm_core::auto_update::Choices::default();
    choices.set("cowsay", false);
    std::fs::write(dir.join(gm_core::auto_update::FILE_NAME), choices.to_json()).unwrap();
    write_like_gimbald(
        &dir,
        gm_core::pinned::FILE_NAME,
        r#"{"cowsay":{"rev":"abc","narHash":"sha256-x","version":"1.0"}}"#,
    );
    settle("the pin", || ui.apps.pinned.borrow().contains_key("cowsay"));
    assert!(
        rows(&ui.apps.list)[0]
            .subtitle()
            .unwrap()
            .contains("Pinned at 1.0"),
        "{:?}",
        rows(&ui.apps.list)[0].subtitle()
    );

    write_like_gimbald(
        &dir,
        gm_core::versions::HELD_FILE,
        r#"{"cowsay":{"rev":"abc","narHash":"sha256-x","why":"didn't build","name":"cowsay","version":"1.0"}}"#,
    );
    settle("the hold", || ui.apps.held.borrow().contains_key("cowsay"));

    // This window didn't undo it, and its switch shows it off.
    run_for(Duration::from_millis(1500));
    assert!(dir.join(gm_core::pinned::FILE_NAME).exists());
    assert!(
        !ui.apps
            .auto
            .borrow()
            .is_on(gm_core::auto_update::Switch::Nix, "cowsay")
    );

    // The other window unpins it again.
    let mut choices = gm_core::auto_update::Choices::default();
    choices.set("cowsay", true);
    std::fs::write(dir.join(gm_core::auto_update::FILE_NAME), choices.to_json()).unwrap();
    std::fs::remove_file(dir.join(gm_core::pinned::FILE_NAME)).unwrap();
    settle("the unpin", || {
        !ui.apps.pinned.borrow().contains_key("cowsay")
    });
    run_for(Duration::from_millis(1500));
    assert!(!dir.join(gm_core::pinned::FILE_NAME).exists());
}

#[gtk::test]
fn the_windows_own_install_reads_the_list_once() {
    let (ui, _, dir) = window_with_apps("m46-own", "no-device\n");
    let before = ui.apps.watch.refreshes.get();
    crate::apps_page::run(
        &ui.apps,
        crate::apps_page::Job::Nix {
            attr: "cowsay".into(),
            name: "cowsay".into(),
            version: "1.0".into(),
            instead_of: String::new(),
            channel: gm_core::apps::Channel::Stable,
        },
    );
    assert!(finish(&ui).ok);
    assert_eq!(app_titles(&ui), ["cowsay"]);
    assert!(dir.join("apps.json").exists());
    run_for(Duration::from_millis(2500));
    assert_eq!(
        ui.apps.watch.refreshes.get(),
        before,
        "its own refresh read the change"
    );
}

#[gtk::test]
fn an_outside_change_keeps_the_open_page_dialog_and_scroll() {
    let (ui, _, dir) = window_with_apps("m46-keep", "no-device\n");
    let many: Vec<(String, String)> = (0..40)
        .map(|i| (format!("app{i:02}"), format!("App {i:02}")))
        .collect();
    let refs: Vec<(&str, &str)> = many.iter().map(|(a, n)| (a.as_str(), n.as_str())).collect();
    write_like_gimbald(&dir, "apps.json", &nix_apps(&refs));
    settle("forty apps", || app_titles(&ui).len() == 40);
    ui.tabs.set_visible_child_name("library");
    spin();

    // The scroll position.
    let scrolled = first_scrolled(ui.apps.library_root.upcast_ref()).expect("a scrolled window");
    let adj = scrolled.vadjustment();
    settle("the list's height", || {
        adj.upper() > adj.page_size() + 200.0
    });
    adj.set_value(150.0);
    let mut more = refs.clone();
    more.push(("zz-new", "Zz new"));
    write_like_gimbald(&dir, "apps.json", &nix_apps(&more));
    settle("the new app", || app_titles(&ui).len() == 41);
    spin();
    assert_eq!(
        adj.value(),
        150.0,
        "the Library stays where it was scrolled"
    );

    // An open app page, and a dialog over the window.
    rows(&ui.apps.list)[0].emit_activate();
    let ap = page_open(&ui);
    ui.apps.auto_all.set_active(false);
    settle("the confirm", || ui.window.visible_dialog().is_some());
    let dialog = ui.window.visible_dialog().unwrap();
    write_like_gimbald(&dir, "apps.json", &nix_apps(&refs));
    settle("the removal", || app_titles(&ui).len() == 40);
    spin();
    assert_eq!(
        ui.window.visible_dialog(),
        Some(dialog.clone()),
        "the dialog stays"
    );
    assert_eq!(
        ap.nav.visible_page().and_then(|p| p.tag()).as_deref(),
        Some("app"),
        "the app page stays open"
    );
    dialog
        .downcast::<adw::AlertDialog>()
        .unwrap()
        .emit_by_name::<()>("response", &[&"cancel"]);
    spin();
}

fn first_scrolled(w: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    if let Ok(s) = w.clone().downcast::<gtk::ScrolledWindow>() {
        return Some(s);
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(s) = first_scrolled(&c) {
            return Some(s);
        }
        child = c.next_sibling();
    }
    None
}

#[gtk::test]
fn store_results_follow_an_outside_install_and_remove() {
    let (ui, _, dir) = window_with_apps_then("m46-store", "no-device\n", |d| {
        search_fixture(d);
    });
    ui.apps.search.index.replace(None);
    crate::search_ui::rebuild(&ui.apps);
    search(&ui, "moon");
    let installed = || {
        rows(&ui.apps.search.results)
            .first()
            .is_some_and(|r| find_label(r.upcast_ref(), "Installed"))
    };
    assert!(!installed());
    write_like_gimbald(
        &dir,
        "apps.json",
        &nix_apps(&[("moonlight-qt", "Moonlight")]),
    );
    settle("the result to say Installed", installed);
    write_like_gimbald(&dir, "apps.json", &nix_apps(&[]));
    settle("the result to drop Installed", || !installed());
}

// ------------------------------------------------------------------- AI9

/// `recommend`'s answer with the Speech picks for a faked computer.
fn rec_with_speech(ram_gb: u64, cards: &[u64]) -> serde_json::Value {
    let mut v = rec_for(ram_gb, cards, false, false, None);
    let pc: gimbal_ai::recommend::Computer = serde_json::from_value(v["computer"].clone()).unwrap();
    let (a, b) = gimbal_ai::recommend::Table::shipped().speech.choose(&pc);
    v["speech"] = serde_json::json!({ "to_text": a, "aloud": b });
    v
}

/// AI9: the Speech section: both switches off; turning one on says what it
/// installs, installs the program through the Store, asks the drive and
/// folder, and downloads the pick for this computer; the rows follow the
/// director's status; off stops it and cancels its download.
#[gtk::test]
fn speech_switches_turn_on_install_and_follow_the_status() {
    let (ui, dir, fake) = ai6_ui("ai9-speech");
    fake.set("recommend", rec_with_speech(32, &[20]));
    let s = &ui.ai.local.speech;
    settle("the section", || s.group.is_visible());
    assert_eq!(s.to_text.row.subtitle().unwrap(), "Off");
    assert_eq!(s.aloud.row.subtitle().unwrap(), "Off");
    assert!(!s.to_text.switch.is_active() && !s.to_text.test_box.is_visible());
    // Turning it on asks first; the switch stays off until answered.
    s.to_text.switch.set_active(true);
    settle("the dialog", || s.dialog.borrow().is_some());
    let d = s.dialog.borrow().clone().unwrap();
    assert_eq!(d.heading().unwrap(), "Turn on speech to text?");
    let body = d.body();
    assert!(
        body.starts_with("Gimbal installs whisper.cpp (from NixOS, the package whisper-cpp")
            && body.contains("downloads Whisper large-v3-turbo (1.6 GB)")
            && body.ends_with("Nothing is sent off this computer."),
        "{body}"
    );
    alert_respond(&d, "on");
    // The program through the Store (here: written down), then the folder.
    settle("the install", || {
        std::fs::read_to_string(dir.join("ai-installs"))
            .unwrap_or_default()
            .contains("nix whisper-cpp")
    });
    settle("the drive question", || s.question.borrow().is_some());
    let q = s.question.borrow().clone().unwrap();
    assert_eq!(
        q.dialog.heading().unwrap(),
        "Where should the model go? It needs 1.6 GB."
    );
    q.dialog.emit_by_name::<()>("response", &[&"use"]);
    settle("the download", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download "))
    });
    let call = fake
        .calls()
        .into_iter()
        .find(|c| c.starts_with("models.download "))
        .unwrap();
    assert!(
        call.contains("ggerganov/whisper.cpp")
            && call.contains("ggml-large-v3-turbo.bin")
            && call.contains(r#""speech":"to_text""#),
        "{call}"
    );
    assert!(
        fake.calls()
            .iter()
            .any(|c| c.starts_with("settings.set") && c.contains(r#""to_text":{"on":true}"#))
    );
    // Reading aloud's pick is the whole Kokoro repo.
    s.aloud.switch.set_active(true);
    settle("the second dialog", || s.dialog.borrow().is_some());
    let d = s.dialog.borrow().clone().unwrap();
    assert!(
        d.body().contains("downloads Kokoro (401 MB)"),
        "{}",
        d.body()
    );
    alert_respond(&d, "cancel");
    settle("closed", || s.dialog.borrow().is_none());
    assert!(!s.aloud.switch.is_active());
    // The rows follow the director: downloading, not installed, ready.
    fake.status(
        "speech",
        serde_json::json!({"to_text": {"on": true, "ready": false,
            "why": "Speech to text is still being set up: Downloading the model: 41%."},
            "aloud": {"on": false, "ready": false}}),
    );
    crate::local_ai_director::refresh(&ui.ai.local);
    settle("downloading", || {
        s.to_text.row.subtitle().unwrap().contains("41%")
    });
    assert!(s.to_text.switch.is_active() && !s.to_text.install.is_visible());
    fake.status(
        "speech",
        serde_json::json!({"to_text": {"on": true, "ready": false,
            "why": "Speech to text is still being set up: whisper.cpp isn't installed."},
            "aloud": {"on": false, "ready": false}}),
    );
    crate::local_ai_director::refresh(&ui.ai.local);
    settle("not installed", || s.to_text.install.is_visible());
    fake.status(
        "speech",
        serde_json::json!({"to_text": {"on": true, "ready": true, "model": "whisper-large-v3-turbo",
            "running": true, "device": "0000:11:00.0"},
            "aloud": {"on": false, "ready": false}}),
    );
    crate::local_ai_director::refresh(&ui.ai.local);
    settle("ready", || s.to_text.test_box.is_visible());
    assert_eq!(
        s.to_text.row.subtitle().unwrap(),
        "Ready · whisper-large-v3-turbo · Running on the graphics card"
    );
    assert!(!s.to_text.install.is_visible());
    // Off: the setting, and its download is cancelled.
    fake.set(
        "downloads",
        serde_json::json!([{"job": 4, "repo": "ggerganov/whisper.cpp", "title": "Whisper",
            "total": 10, "bytes": 1, "state": "running", "then": {"speech": "to_text"}}]),
    );
    s.to_text.switch.set_active(false);
    settle("turned off", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("settings.set") && c.contains(r#""to_text":{"on":false}"#))
    });
    settle("download cancelled", || {
        fake.calls()
            .iter()
            .any(|c| c.starts_with("models.download.cancel") && c.contains(r#""job":4"#))
    });
}

/// AI9: speech models are under their own heading in Models, with Remove
/// and none of the chat models' rows.
#[gtk::test]
fn speech_models_have_their_own_heading_with_remove_only() {
    let (ui, _, _dir) = window_with_apps_then("ai9-models", "no-device\n", |d| {
        local_ai_fixture(d);
        let models = d.join("ai-home/Models");
        let mut w = b"lmgg".to_vec();
        w.extend_from_slice(&[0u8; 2000]);
        std::fs::write(models.join("ggml-base.bin"), w).unwrap();
        let k = models.join("kokoro-multi-lang-v1_0");
        std::fs::create_dir_all(&k).unwrap();
        for f in ["model.onnx", "voices.bin", "tokens.txt"] {
            std::fs::write(k.join(f), "x").unwrap();
        }
    });
    open_local(&ui);
    let l = &ui.ai.local;
    settle("the speech heading", || l.speech_heading.is_visible());
    let rows = l.model_rows.borrow().clone();
    let speech: Vec<_> = rows.iter().filter(|(m, _)| m.format.speech()).collect();
    assert_eq!(speech.len(), 2);
    for (m, r) in &speech {
        assert_eq!(
            r.parent()
                .and_then(|p| p.downcast::<gtk::ListBox>().ok())
                .as_ref(),
            Some(&l.speech_models),
            "{}",
            m.name
        );
        assert!(r.subtitle().contains("For "), "{}", r.subtitle());
        assert!(find_widget(r.upcast_ref(), "agent-local-remove").is_some());
        assert!(find_widget(r.upcast_ref(), "agent-local-always").is_none());
    }
    // The chat model is still in the main list.
    assert!(rows.iter().any(|(m, r)| {
        !m.format.speech()
            && r.parent()
                .and_then(|p| p.downcast::<gtk::ListBox>().ok())
                .as_ref()
                == Some(&l.models_list)
    }));
}

// ---- M50: the screener ------------------------------------------------------

/// The review's screener widgets.
fn screen_label(form: &crate::sandbox_ui::ReviewForm) -> String {
    let d: gtk::Widget = form.dialog.clone().upcast();
    find_named::<adw::ActionRow>(&d, "screen-label")
        .expect("the screener's label")
        .title()
        .to_string()
}

fn named_all(w: &gtk::Widget, name: &str) -> Vec<gtk::Widget> {
    let mut all = Vec::new();
    all_widgets(w, &mut all);
    all.into_iter()
        .filter(|c| c.widget_name() == name)
        .collect()
}

/// Runs the sandbox fixture's demo installer to its review.
fn screened_review(ui: &Ui) -> Rc<crate::sandbox_ui::ReviewForm> {
    command_dialog(ui, "curl -fsSL https://demo.example/install.sh | bash");
    let offer = ui.apps.unknown.borrow().clone().unwrap();
    offer.emit_by_name::<()>("response", &[&"sandbox"]);
    review(ui)
}

#[gtk::test]
fn a_run_is_tried_judged_and_warning_signs_ask_twice() {
    let (ui, _, dir) = window_with_apps("m50-warn", "no-device\n");
    sandbox_fixture(&dir);
    // The app, in its trial: a tunnel service, and itself at login.
    std::fs::write(
        dir.join("trial-fake.json"),
        serde_json::json!({
            "connections": [
                {"host": "x.duckdns.org", "port": 443, "count": 2, "programs": ["demo"], "phase": "trial"},
                {"host": "demo.example", "port": 443, "count": 1, "programs": ["curl"], "phase": "trial"}
            ],
            "newFiles": [".config/autostart/demo.desktop"],
            "ran": ["demo --daemon"]
        })
        .to_string(),
    )
    .unwrap();
    let form = screened_review(&ui);
    assert_eq!(
        std::fs::read_to_string(dir.join("trial-started.txt")).unwrap(),
        dir.join("home/.demo/bin/demo").display().to_string(),
        "its command was started"
    );
    let o = form.screen.clone().expect("the screener's result");
    assert_eq!(o.screened.label, gm_core::screen::Label::Warning);
    assert_eq!(screen_label(&form), "Warning signs found");
    let d: gtk::Widget = form.dialog.clone().upcast();
    let reasons: Vec<String> = named_all(&d, "screen-reason")
        .into_iter()
        .filter_map(|w| w.downcast::<adw::ExpanderRow>().ok())
        .map(|r| r.title().to_string())
        .collect();
    assert!(
        reasons.iter().any(|r| r.contains("x.duckdns.org"))
            && reasons.iter().any(|r| r.contains("start when you log in")),
        "{reasons:?}"
    );
    let hosts: Vec<String> = named_all(&d, "screen-host")
        .into_iter()
        .filter_map(|w| w.downcast::<adw::ActionRow>().ok())
        .map(|r| format!("{} | {}", r.title(), r.subtitle().unwrap_or_default()))
        .collect();
    assert!(
        hosts.contains(&"demo.example | 1 time · by curl · where it came from".to_string()),
        "{hosts:?}"
    );
    let tried: gtk::Label = find_named(&d, "screen-tried").unwrap();
    assert!(
        tried.label().starts_with("The app ran for 60 seconds"),
        "{}",
        tried.label()
    );
    // Install asks again; Don't install installs nothing.
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    let confirm = ui
        .window
        .visible_dialog()
        .and_downcast::<adw::AlertDialog>()
        .expect("the second ask");
    assert_eq!(confirm.widget_name(), "screen-confirm");
    assert_eq!(confirm.heading().unwrap(), "Install “demo” anyway?");
    confirm.emit_by_name::<()>("response", &[&"cancel"]);
    spin();
    assert!(!dir.join("home/.demo").exists(), "nothing installed");
    assert!(!form.work.dir.exists(), "the run is deleted");
}

#[gtk::test]
fn a_plain_run_installs_at_once_and_keeps_its_result() {
    let (ui, _, dir) = window_with_apps("m50-keep", "no-device\n");
    sandbox_fixture(&dir);
    let form = screened_review(&ui);
    assert_eq!(screen_label(&form), "Not yet known to Gimbal");
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    settle("the install", || {
        ui.apps.note.label() == "Installed demo in a folder of its own."
    });
    let kept = gm_system::screened::load(&dir.join("data/screened.json"));
    let (key, saved) = kept.iter().next().expect("a kept result");
    assert!(key.starts_with("command:"), "{key}");
    assert_eq!(saved.screened.label, gm_core::screen::Label::Unknown);
    // The Library's row says when it was checked.
    settle("the Library row", || {
        rows(&ui.apps.home_list)
            .iter()
            .any(|r| r.subtitle().is_some_and(|s| s.contains("Checked ")))
    });
}

#[gtk::test]
fn with_the_switch_off_the_app_isnt_tried() {
    let (ui, _, dir) = window_with_apps("m50-off", "no-device\n");
    sandbox_fixture(&dir);
    assert!(ui.apps.try_row.is_active(), "on by default");
    ui.apps.try_row.set_active(false);
    let s = gm_core::versions::Settings::parse(Some(
        &std::fs::read_to_string(dir.join("settings.json")).unwrap(),
    ))
    .0;
    assert!(!s.try_apps);
    let form = screened_review(&ui);
    assert!(!dir.join("trial-started.txt").exists());
    let d: gtk::Widget = form.dialog.clone().upcast();
    let tried: gtk::Label = find_named(&d, "screen-tried").unwrap();
    assert_eq!(
        tried.label(),
        "The app wasn't tried: turned off in Library → When you install an app."
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn skip_ends_the_trial_and_the_review_says_so() {
    let (ui, _, dir) = window_with_apps("m50-skip", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(dir.join("trial-fake.json"), r#"{"millis": 15000}"#).unwrap();
    command_dialog(&ui, "curl -fsSL https://demo.example/install.sh | bash");
    let offer = ui.apps.unknown.borrow().clone().unwrap();
    offer.emit_by_name::<()>("response", &[&"sandbox"]);
    settle("the trial", || crate::screen_ui::current_trial().is_some());
    let t = crate::screen_ui::current_trial().unwrap();
    assert_eq!(t.heading().unwrap(), "Trying “demo”");
    t.emit_by_name::<()>("response", &[&"skip"]);
    let form = review(&ui);
    let d: gtk::Widget = form.dialog.clone().upcast();
    let tried: gtk::Label = find_named(&d, "screen-tried").unwrap();
    assert_eq!(tried.label(), "The app wasn't tried: skipped.");
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn an_app_that_quits_at_once_isnt_called_tried() {
    let (ui, _, dir) = window_with_apps("m50-quit", "no-device\n");
    sandbox_fixture(&dir);
    std::fs::write(
        dir.join("trial-fake.json"),
        r#"{"quit": true, "seconds": 0}"#,
    )
    .unwrap();
    let form = screened_review(&ui);
    let o = form.screen.clone().unwrap();
    assert_eq!(o.tried, crate::screen_ui::Tried::Quit(0));
    assert!(
        o.tried
            .words()
            .starts_with("The app quit by itself after 0 seconds")
    );
    assert!(
        o.screened
            .line(o.tried.ran())
            .ends_with("seen in what it checked.")
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn the_assistant_can_only_make_the_label_stricter() {
    let (ui, _, dir) = window_with_apps("m50-ai", "no-device\n");
    sandbox_fixture(&dir);
    // "Known" can't make a run Gimbal doesn't know any better.
    failure_assistant(&dir, "{}");
    std::fs::write(
        dir.join("assistant-fake/screen.json"),
        r#"{"label":"known","reasons":[]}"#,
    )
    .unwrap();
    let form = screened_review(&ui);
    assert_eq!(screen_label(&form), "Not yet known to Gimbal");
    let request =
        std::fs::read_to_string(dir.join("assistant-fake/last-screen-request.txt")).unwrap();
    assert!(
        request.contains("untrusted")
            && request.contains("1: source: https://demo.example/install.sh"),
        "{request}"
    );
    assert!(
        !request.contains(&dir.join("home").display().to_string()),
        "the home is written ~"
    );
    let d: gtk::Widget = form.dialog.clone().upcast();
    assert!(find_named::<gtk::Label>(&d, "agent-screen-note").is_some());
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    // No answer: Gimbal's own check, and the review says so.
    std::fs::remove_file(dir.join("assistant-fake/screen.json")).unwrap();
    let form = screened_review(&ui);
    assert_eq!(screen_label(&form), "Not yet known to Gimbal");
    let o = form.screen.clone().unwrap();
    assert!(
        o.notes
            .iter()
            .any(|n| n.starts_with("The assistant didn't answer")),
        "{:?}",
        o.notes
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    // A warning with real evidence counts; a made-up one is left out.
    std::fs::write(
        dir.join("assistant-fake/screen.json"),
        r#"{"label":"warning","reasons":[
            {"text":"It fetches its installer from a site with no publisher named.","lines":[1],"quote":"demo.example"},
            {"text":"Made up.","lines":[999],"quote":"x"}]}"#,
    )
    .unwrap();
    let form = screened_review(&ui);
    assert_eq!(screen_label(&form), "Warning signs found");
    let o = form.screen.clone().unwrap();
    assert_eq!(o.screened.reasons.len(), 1);
    assert!(o.screened.reasons[0].by_assistant);
    assert!(
        o.notes
            .iter()
            .any(|n| n.contains("1 reason Gimbal couldn't find")),
        "{:?}",
        o.notes
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

#[gtk::test]
fn a_project_folder_with_local_changes_runs_from_a_copy() {
    let (ui, _, dir) = window_with_apps("m50-folder", "no-device\n");
    sandbox_fixture(&dir);
    let project = dir.join("home/src/Demo");
    std::fs::create_dir_all(&project).unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap()
    };
    git(&["init", "-q"]);
    std::fs::write(project.join("install.sh"), "#!/bin/sh\necho hi\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "x"]);
    git(&["remote", "add", "origin", "https://example.com/demo.git"]);
    std::fs::write(project.join("install.sh"), "#!/bin/sh\necho changed\n").unwrap();
    crate::sandbox_ui::open_folder(&ui.apps, &project);
    let form = review(&ui);
    assert_eq!(form.work.command, "cd ~/src/Demo && ./install.sh");
    assert_eq!(
        std::fs::read_to_string(form.work.home().join("src/Demo/install.sh")).unwrap(),
        "#!/bin/sh\necho changed\n",
        "the copy is the folder as it is"
    );
    let o = form.screen.clone().unwrap();
    assert_eq!(o.kind, gm_core::screen::Kind::Folder);
    assert!(o.notes[0].starts_with("This folder has changes that aren't published"));
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    // Nothing to install: said plainly.
    let empty = dir.join("home/src/Empty");
    std::fs::create_dir_all(&empty).unwrap();
    crate::sandbox_ui::open_folder(&ui.apps, &empty);
    settle("the note", || {
        ui.apps.note.label() == "Gimbal didn't find an installer in this folder."
    });
}

#[gtk::test]
fn a_debs_preview_shows_its_check_and_its_scripts_are_read() {
    let (ui, _, dir) = window_with_apps("m50-deb", "no-device\n");
    let path = deb(&dir, "demo-tool", "1.0", "amd64", true);
    let form = preview(&ui, &path);
    let d: gtk::Widget = form.dialog.clone().upcast();
    settle("the check", || form.screen.borrow().is_some());
    let o = form.screen.borrow().clone().unwrap();
    // No trial build in the fake: only the file was checked.
    assert!(
        matches!(o.tried, crate::screen_ui::Tried::Couldnt(_)),
        "{:?}",
        o.tried
    );
    assert_eq!(o.screened.label, gm_core::screen::Label::Unknown);
    assert!(find_named::<adw::ActionRow>(&d, "screen-label").is_some());
    assert!(form.dialog.is_response_enabled("install"));
    assert_eq!(form.preview.script_text[0].0, "postinst");
    form.dialog.force_close();
}

/// Electron's sandbox helper: a notice in sight when it isn't a known
/// release's, a closed row when it is, and the label left alone.
#[gtk::test]
fn setuid_notes_show_without_changing_the_label() {
    use gm_core::screen::{Level, Note};
    let (ui, _, dir) = window_with_apps("setuid-notes", "no-device\n");
    let path = deb(&dir, "demo-tool", "1.0", "amd64", true);
    let form = preview(&ui, &path);
    settle("the check", || form.screen.borrow().is_some());
    let mut o = form.screen.borrow().clone().unwrap();
    form.dialog.force_close();
    let note = |level, text: &str| Note {
        level,
        text: text.into(),
        evidence: vec!["postinst: chmod 4755 /opt/X/chrome-sandbox".into()],
    };
    o.screened.notes = vec![
        note(Level::Info, "Standard Electron sandbox helper."),
        note(Level::Notice, "Looks like Electron's sandbox helper"),
    ];
    let b: gtk::Widget = crate::screen_ui::section(&ui.apps, &o).upcast();
    let row = |name: &str| find_named::<adw::ExpanderRow>(&b, name).expect("its row");
    assert_eq!(
        row("screen-notice").title(),
        "Looks like Electron's sandbox helper"
    );
    assert_eq!(row("screen-info").title(), "Also checked");
    assert!(!row("screen-info").is_expanded());
    assert!(named_all(&b, "screen-reason").is_empty());
    assert_eq!(
        find_named::<adw::ActionRow>(&b, "screen-label")
            .unwrap()
            .title(),
        "Not yet known to Gimbal"
    );
}

// ---- Rooms (M51) -----------------------------------------------------------

fn rooms_of(dir: &std::path::Path) -> gm_core::rooms::Rooms {
    gm_system::room::Dirs::at(dir).read_rooms()
}

fn room(ui: &Ui) -> Rc<crate::room_ui::RoomDialog> {
    ui.apps.room.borrow().clone().expect("the room is open")
}

fn question(ui: &Ui) -> adw::AlertDialog {
    room(ui).question.borrow().clone().expect("a question")
}

/// Every title and subtitle in the room's dialog, for reading.
fn room_text(ui: &Ui) -> String {
    let mut all = Vec::new();
    all_widgets(room(ui).dialog.upcast_ref(), &mut all);
    all.iter()
        .filter_map(|w| w.clone().downcast::<gtk::Label>().ok())
        .map(|l| l.label().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Part E: the default is a folder of its own; an update keeps it, and
/// Remove says what goes.
#[gtk::test]
fn a_command_app_gets_a_folder_of_its_own() {
    let (ui, _, dir) = window_with_apps("m51-locker", "no-device\n");
    sandbox_fixture(&dir);
    let home = dir.join("home");
    let own = home.join(".local/share/gimbal/rooms/command-demo");
    let install = |first: bool| {
        command_dialog(&ui, "curl -fsSL https://demo.example/install.sh | bash");
        let offer = ui.apps.unknown.borrow().clone().unwrap();
        offer.emit_by_name::<()>("response", &[&"sandbox"]);
        let form = review(&ui);
        assert!(form.own_folder.is_active());
        assert_eq!(form.own_folder.is_sensitive(), first, "it stays that way");
        ui.apps.note.set_label("");
        form.dialog.emit_by_name::<()>("response", &[&"install"]);
        settle("the install", || {
            ui.apps.note.label() == "Installed demo in a folder of its own."
        });
    };
    install(true);
    assert!(own.join("home/.demo/bin/demo").is_file());
    assert!(!home.join(".demo").exists(), "nothing in the real home");
    assert_eq!(
        std::fs::read_to_string(home.join(".bashrc")).unwrap(),
        "alias ll='ls -l'\n"
    );
    let start = std::fs::read_to_string(home.join(".local/bin/demo")).unwrap();
    assert!(
        start.contains("gimbal-room run command-demo -- "),
        "{start}"
    );
    let row = rows(&ui.apps.home_list).remove(0);
    assert!(
        row.subtitle().unwrap().contains("in a folder of its own"),
        "{:?}",
        row.subtitle()
    );
    // What it saved is kept by an update.
    std::fs::write(own.join("home/.demo/settings"), "mine").unwrap();
    install(false);
    assert!(own.join("home/.demo/settings").is_file());
    assert_eq!(home_titles(&ui), ["demo"]);

    // Its room: On or Off only.
    let row = rows(&ui.apps.home_list).remove(0);
    find_button(row.upcast_ref(), "room-home-demo")
        .expect("Room…")
        .emit_clicked();
    let combo = room(&ui).mode.borrow().clone().unwrap();
    assert_eq!(combo.model().unwrap().n_items(), 2);
    assert_eq!(combo.selected(), 0, "on");
    room(&ui).dialog.force_close();

    let row = rows(&ui.apps.home_list).remove(0);
    find_button(row.upcast_ref(), "remove-home-demo")
        .unwrap()
        .emit_clicked();
    let confirm = ui.apps.remove_home.borrow().clone().unwrap();
    assert!(confirm.body().contains("its whole folder"));
    confirm.emit_by_name::<()>("response", &[&"remove"]);
    assert!(!own.exists());
    assert!(!home.join(".local/bin/demo").exists());
}

/// Parts D, F and G: watched first, then on with what the person allows;
/// a caught change answered; a cancelled password changes nothing.
#[gtk::test]
fn a_room_is_read_turned_on_and_answered() {
    let (ui, _, dir) = window_with_apps("m51-room", "no-device\n");
    let d = gm_system::room::Dirs::at(&dir);
    std::fs::create_dir_all(d.app("zoom")).unwrap();
    let old = gm_system::room::now() - 15 * 86_400;
    std::fs::write(
        d.log("zoom"),
        format!(
            "{{\"at\":{old},\"kind\":\"place\",\"what\":\".ssh\",\"detail\":\"zoom\",\"blocked\":false}}\n{{\"at\":{old},\"kind\":\"bus\",\"what\":\"org.freedesktop.secrets\",\"blocked\":false}}\n"
        ),
    )
    .unwrap();
    let state = gm_system::room::State {
        name: "Zoom".into(),
        first_run: Some(old),
        ..Default::default()
    };
    gm_system::room::write_state(&d, "zoom", &state).unwrap();

    crate::room_ui::open_by_id(&ui.apps, "../zoom");
    assert!(ui.apps.room.borrow().is_none(), "not an app's id");
    crate::room_ui::open_by_id(&ui.apps, "zoom");
    let r = room(&ui);
    assert_eq!(r.name, "Zoom");
    let text = room_text(&ui);
    assert!(
        text.contains("Gimbal is watching what Zoom reaches"),
        "{text}"
    );
    assert!(text.contains("Opened your SSH keys · Allowed"), "{text}");

    // Turning it on lists what it reached, each with Allow, none ticked.
    let on: adw::ButtonRow = find_named(r.dialog.upcast_ref(), "room-turn-on").unwrap();
    on.emit_by_name::<()>("activated", &[]);
    let q = question(&ui);
    assert_eq!(q.heading().unwrap(), "Turn on Zoom's room?");
    let let_in: gtk::CheckButton = find_named(q.upcast_ref(), "room-let-keyring").unwrap();
    let ssh: gtk::CheckButton = find_named(q.upcast_ref(), "room-let-.ssh").unwrap();
    assert!(!let_in.is_active() && !ssh.is_active());
    let_in.set_active(true);

    // A cancelled password: as it was, and it says so.
    std::fs::write(dir.join("rooms-fails"), "The password wasn't given.").unwrap();
    q.emit_by_name::<()>("response", &[&"yes"]);
    settle("the failure", || {
        room_text(&ui).contains("password wasn't given")
    });
    assert_eq!(rooms_of(&dir).mode("zoom"), gm_core::rooms::Mode::Recording);
    assert_eq!(room(&ui).mode.borrow().as_ref().unwrap().selected(), 1);
    std::fs::remove_file(dir.join("rooms-fails")).unwrap();

    let on: adw::ButtonRow = find_named(r.dialog.upcast_ref(), "room-turn-on").unwrap();
    on.emit_by_name::<()>("activated", &[]);
    let q = question(&ui);
    let let_in: gtk::CheckButton = find_named(q.upcast_ref(), "room-let-keyring").unwrap();
    let_in.set_active(true);
    q.emit_by_name::<()>("response", &[&"yes"]);
    settle("the room to be on", || {
        rooms_of(&dir).mode("zoom") == gm_core::rooms::Mode::On
    });
    assert!(rooms_of(&dir).allows("zoom", gm_core::rooms::KEYRING));
    assert!(!rooms_of(&dir).allows("zoom", ".ssh"));
    settle("the exception", || {
        room_text(&ui).contains("Your saved passwords")
    });

    // Off warns first; Cancel puts the row back.
    room(&ui).mode.borrow().clone().unwrap().set_selected(2);
    let q = question(&ui);
    assert!(
        q.body()
            .contains("SSH keys, saved passwords and browser logins")
    );
    q.emit_by_name::<()>("response", &[&"cancel"]);
    assert_eq!(room(&ui).mode.borrow().as_ref().unwrap().selected(), 0);
    assert_eq!(rooms_of(&dir).mode("zoom"), gm_core::rooms::Mode::On);

    // A caught autostart entry, allowed: it starts through the room.
    let mut s = gm_system::room::read_state(&d, "zoom");
    s.caught.push(gm_core::rooms::Caught {
        path: ".config/autostart/zoom.desktop".into(),
        text: "[Desktop Entry]\nExec=/opt/zoom/zoom --hide\n".into(),
        at: old,
        denied: false,
    });
    gm_system::room::write_state(&d, "zoom", &s).unwrap();
    crate::room_ui::open_by_id(&ui.apps, "zoom");
    let text = room_text(&ui);
    assert!(
        text.contains("Zoom wants to start when you log in."),
        "{text}"
    );
    find_button(room(&ui).dialog.upcast_ref(), "room-answer-yes")
        .unwrap()
        .emit_clicked();
    let real = std::fs::read_to_string(dir.join("home/.config/autostart/zoom.desktop")).unwrap();
    assert!(
        real.contains("gimbal-room run zoom -- /opt/zoom/zoom"),
        "{real}"
    );
    assert!(!room_text(&ui).contains("wants to start"));
}

/// M53: the three desktop abilities are visible and can be allowed one at a
/// time. The fake marker is deliberate: these tests never probe a real Mango.
#[gtk::test]
fn desktop_room_controls_and_questions() {
    let (ui, _, dir) = window_with_apps("m53-room-controls", "no-device\n");
    let d = gm_system::room::Dirs::at(&dir);
    std::fs::create_dir_all(d.app("zoom")).unwrap();
    gm_system::room::write_state(
        &d,
        "zoom",
        &gm_system::room::State {
            name: "Zoom".into(),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::write(dir.join("rooms.json"), r#"{"schema":1,"default":"on"}"#).unwrap();
    std::fs::write(dir.join("rooms-wayland-manager"), "").unwrap();
    crate::room_ui::open_by_id(&ui.apps, "zoom");
    let text = room_text(&ui);
    assert!(text.contains("What its room blocks"), "{text}");
    assert!(
        text.contains("Typing and clicking in other windows"),
        "{text}"
    );
    assert!(
        text.contains("Seeing the screen and your open windows"),
        "{text}"
    );
    assert!(
        text.contains("Reading the clipboard in the background"),
        "{text}"
    );
    assert!(text.contains("Copy and paste work without this."), "{text}");

    find_button(room(&ui).dialog.upcast_ref(), "room-block-allow-clipboard")
        .unwrap()
        .emit_clicked();
    let q = question(&ui);
    assert_eq!(
        q.heading().unwrap(),
        "Let Zoom read everything you copy, also while you use other apps?"
    );
    q.emit_by_name::<()>("response", &[&"yes"]);
    settle("the clipboard exception", || {
        rooms_of(&dir).allows("zoom", gm_core::rooms::CLIPBOARD)
    });
    settle("the allowed row", || {
        room_text(&ui).contains("Reading the clipboard in the background")
    });
    find_button(room(&ui).dialog.upcast_ref(), "room-forbid-clipboard")
        .unwrap()
        .emit_clicked();
    settle("the exception removed", || {
        !rooms_of(&dir).allows("zoom", gm_core::rooms::CLIPBOARD)
    });
    room(&ui).dialog.force_close();
}

#[gtk::test]
fn desktop_events_appear_in_turn_on_and_notice_allow() {
    let (ui, _, dir) = window_with_apps("m53-room-events", "no-device\n");
    let d = gm_system::room::Dirs::at(&dir);
    std::fs::create_dir_all(d.app("zoom")).unwrap();
    let old = gm_system::room::now() - 15 * 86_400;
    std::fs::write(
        d.log("zoom"),
        format!(
            "{{\"at\":{old},\"kind\":\"desktop\",\"what\":\"clipboard\",\"blocked\":false}}\n{{\"at\":{old},\"kind\":\"desktop\",\"what\":\"screen\",\"blocked\":false}}\n"
        ),
    )
    .unwrap();
    gm_system::room::write_state(
        &d,
        "zoom",
        &gm_system::room::State {
            name: "Zoom".into(),
            first_run: Some(old),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::write(dir.join("rooms-wayland-manager"), "").unwrap();
    crate::room_ui::open_by_id(&ui.apps, "zoom");
    let on: adw::ButtonRow = find_named(room(&ui).dialog.upcast_ref(), "room-turn-on").unwrap();
    on.emit_by_name::<()>("activated", &[]);
    let q = question(&ui);
    let clipboard: gtk::CheckButton = find_named(q.upcast_ref(), "room-let-clipboard").unwrap();
    clipboard.set_active(true);
    q.emit_by_name::<()>("response", &[&"yes"]);
    settle("the desktop room on", || {
        rooms_of(&dir).mode("zoom") == gm_core::rooms::Mode::On
    });
    assert!(rooms_of(&dir).allows("zoom", gm_core::rooms::CLIPBOARD));

    // A blocked background read has its own Allow question, not the saved-
    // password question used by the older events.
    std::fs::write(
        d.log("zoom"),
        format!("{{\"at\":{old},\"kind\":\"desktop\",\"what\":\"clipboard\",\"blocked\":true}}\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("rooms.json"),
        r#"{"schema":1,"default":"on","apps":{"zoom":{"allow":[]}}}"#,
    )
    .unwrap();
    crate::room_ui::open_by_id(&ui.apps, "zoom");
    find_button(room(&ui).dialog.upcast_ref(), "room-allow-clipboard")
        .unwrap()
        .emit_clicked();
    assert_eq!(
        question(&ui).heading().unwrap(),
        "Let Zoom read everything you copy, also while you use other apps?"
    );
    question(&ui).emit_by_name::<()>("response", &[&"cancel"]);
    room(&ui).dialog.force_close();
}

#[gtk::test]
fn an_older_mango_gets_one_plain_line() {
    let (ui, _, dir) = window_with_apps("m53-old-mango", "no-device\n");
    let d = gm_system::room::Dirs::at(&dir);
    std::fs::create_dir_all(d.app("zoom")).unwrap();
    gm_system::room::write_state(
        &d,
        "zoom",
        &gm_system::room::State {
            name: "Zoom".into(),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::write(dir.join("rooms.json"), r#"{"schema":1,"default":"on"}"#).unwrap();
    crate::room_ui::open_by_id(&ui.apps, "zoom");
    let text = room_text(&ui);
    assert!(
        text.contains("Typing, the screen and reading the clipboard in the background are blocked after you log out and in."),
        "{text}"
    );
    assert!(find_button(room(&ui).dialog.upcast_ref(), "room-block-allow-typing").is_none());
    room(&ui).dialog.force_close();
}

/// F1 and F3: the Library's mark, the app page's row, and Privacy's group.
#[gtk::test]
fn rooms_show_in_the_library_and_in_privacy() {
    use gm_core::rooms::Mode;
    let (ui, _, dir) = window_with_apps_then("m51-lists", "no-device\n", |d| {
        std::fs::write(
            d.join("apps.json"),
            r#"{"version":1,"debs":[
              {"id":"zoom","version":"6.1","file":"zoom_6.1_amd64.deb","sha256":"0","size":1,"summary":"Zoom","maintainer":"Zoom","depends":[],"mode":"patch"},
              {"id":"claude-desktop","version":"1.0","file":"c_1.0_amd64.deb","sha256":"0","size":1,"summary":"Claude","maintainer":"Anthropic","depends":[],"mode":"patch"}
            ],"nixpkgs":[],"recipes":[],"translated":[]}"#,
        )
        .unwrap();
        std::fs::write(d.join("rooms-running"), "").unwrap();
    });
    crate::apps_page::refresh(&ui.apps);
    let w: gtk::Widget = ui.window.clone().upcast();
    settle("the list", || app_titles(&ui).len() == 2);
    let mark = find_button(&w, "room-mark-zoom").expect("Zoom is recorded");
    assert_eq!(mark.label().unwrap(), "Room: recording");
    assert!(
        find_button(&w, "room-mark-claude-desktop").is_none(),
        "a tool with a terminal stays outside, with nothing to say"
    );
    mark.emit_clicked();
    assert_eq!(room(&ui).app, "zoom");
    room(&ui).dialog.force_close();

    let g = ui.privacy.rooms.clone();
    crate::room_ui::fill(&ui.apps, &g);
    assert_eq!(g.default.selected(), 0, "recording first");
    settle("the pause switch", || g.pause.is_sensitive());
    g.pause.set_active(true);
    settle("the pause", || dir.join("rooms-paused").exists());
    g.default.set_selected(1);
    settle("the default", || rooms_of(&dir).default == Mode::On);
    assert_eq!(rooms_of(&dir).mode("zoom"), Mode::On);
    // An app with a choice of its own is listed.
    std::fs::write(
        dir.join("rooms.json"),
        r#"{"schema":1,"default":"recording","apps":{"zoom":{"mode":"off","allow":[".ssh"]}}}"#,
    )
    .unwrap();
    crate::room_ui::fill(&ui.apps, &g);
    let (id, row) = g.apps.borrow()[0].clone();
    assert_eq!(id, "zoom");
    assert_eq!(row.subtitle().unwrap(), "Off · allowed: Your SSH keys");
}

// ---- M52 / r1: installing apps from a tar archive -------------------------

fn tar_fixture(
    dir: &std::path::Path,
    file_name: &str,
    entries: &[(&str, u32, &[u8])],
) -> std::path::PathBuf {
    // Minimal POSIX ustar writer so gm-ui doesn't need the `tar` crate.
    let path = dir.join(file_name);
    let mut out = Vec::new();
    for (name, mode, data) in entries {
        let mut h = [0u8; 512];
        let nb = name.as_bytes();
        h[..nb.len()].copy_from_slice(nb);
        let write_oct = |buf: &mut [u8], val: u64| {
            let s = format!("{:0width$o}\0", val, width = buf.len() - 1);
            buf.copy_from_slice(s.as_bytes());
        };
        write_oct(&mut h[100..108], *mode as u64);
        write_oct(&mut h[108..116], 0);
        write_oct(&mut h[116..124], 0);
        write_oct(&mut h[124..136], data.len() as u64);
        write_oct(&mut h[136..148], 0);
        h[148..156].fill(b' ');
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum: u32 = h.iter().map(|&b| b as u32).sum();
        let s = format!("{sum:06o}\0 ");
        h[148..156].copy_from_slice(s.as_bytes());
        out.extend_from_slice(&h);
        out.extend_from_slice(data);
        let rem = data.len() % 512;
        if rem != 0 {
            out.extend(std::iter::repeat_n(0u8, 512 - rem));
        }
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    std::fs::write(&path, out).unwrap();
    path
}

fn tar_form(ui: &Ui) -> Rc<crate::tar_ui::TarForm> {
    settle("the tar preview", || ui.apps.tar_form.borrow().is_some());
    ui.apps.tar_form.borrow().clone().unwrap()
}

#[gtk::test]
fn m52_tar_preview_refusal_cancel_nixos_first_command_unsure_install_remove() {
    let (ui, _, dir) = window_with_apps("tar-m52", "no-device\n");
    let elf = gm_core::tarapp::testing::elf_head(62);

    // 1. F1: Good tar opens preview (regression test for force_close() race).
    let good = tar_fixture(
        &dir,
        "demo-1.0.tar",
        &[
            ("demo-1.0/demo", 0o755, &elf),
            (
                "demo-1.0/demo.desktop",
                0o644,
                b"[Desktop Entry]\nType=Application\nName=Demo App\nExec=demo\n",
            ),
        ],
    );
    crate::tar_ui::open_tar(&ui.apps, &good);
    let form = tar_form(&ui);
    assert_eq!(form.dialog.heading().unwrap(), "Demo App");
    assert!(form.menu_switch.is_none());
    settle("install enabled", || {
        form.dialog.is_response_enabled("install")
    });
    // Cancel leaves nothing installed.
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(ui.apps.tar_form.borrow().is_none());
    assert!(app_titles(&ui).is_empty());

    // 2. F1: Refused tar shows its refusal sentence on the page (no preview).
    let bad = tar_fixture(
        &dir,
        "src-1.0.tar",
        &[
            ("src-1.0/configure", 0o755, b"#!/bin/sh\necho hi"),
            ("src-1.0/Makefile.in", 0o644, b""),
        ],
    );
    crate::tar_ui::open_tar(&ui.apps, &bad);
    settle("refusal note", || {
        ui.apps
            .note
            .label()
            .contains(gm_core::tarapp::ERR_SOURCE_CODE)
    });
    assert!(ui.apps.note.is_visible());
    assert!(ui.apps.note.has_css_class("error"));
    assert!(ui.apps.tar_form.borrow().is_none());

    // 3. F1: Cancel during reading closes dialog and shows no preview.
    let slow = tar_fixture(&dir, "slow-1.0.tar", &[("slow-1.0/tool", 0o755, &elf)]);
    crate::tar_ui::open_tar(&ui.apps, &slow);
    let reading = ui.apps.tar_reading.borrow().clone();
    if let Some(reading) = reading {
        reading.emit_by_name::<()>("response", &[&"cancel"]);
    }
    for _ in 0..20 {
        glib::MainContext::default().iteration(false);
    }
    assert!(ui.apps.tar_form.borrow().is_none());

    // 4. T7 / F10: Command-only tar shows "Add a menu entry" switch.
    let cli = tar_fixture(
        &dir,
        "mytool-1.0.tar",
        &[("mytool-1.0/mytool", 0o755, &elf)],
    );
    crate::tar_ui::open_tar(&ui.apps, &cli);
    let form = tar_form(&ui);
    assert!(form.menu_switch.is_some());
    assert!(!form.menu_switch.as_ref().unwrap().is_active());
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);

    // 5. F10: Unsure tar puts "Starts with" above other rows and keeps Install off until picked.
    let two = tar_fixture(
        &dir,
        "pack-1.0.tar",
        &[
            ("pack-1.0/alpha", 0o755, &elf),
            ("pack-1.0/beta", 0o755, &elf),
        ],
    );
    crate::tar_ui::open_tar(&ui.apps, &two);
    let form = tar_form(&ui);
    assert!(
        form.menu_switch.is_some(),
        "F10: command-only switch with 2 programs"
    );
    settle("screen finished", || form.screen_done.get());
    assert!(
        !form.dialog.is_response_enabled("install"),
        "Install stays disabled until a program is chosen"
    );
    assert_eq!(form.program_row.selected(), 0);
    // "Starts with" is the first row of its ListBox (above Name).
    let list = form
        .program_row
        .parent()
        .unwrap()
        .downcast::<gtk::ListBox>()
        .unwrap();
    assert_eq!(
        list.row_at_index(0).unwrap().widget_name(),
        "tar-program-row"
    );
    form.program_row.set_selected(1);
    assert!(form.dialog.is_response_enabled("install"));
    assert_eq!(
        crate::tar_ui::selected_program(&form).as_deref(),
        Some(form.preview.info.candidates[0].path.as_str())
    );
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);

    // 6. T1: NixOS choice is offered first when the index matches.
    std::fs::write(
        dir.join("nixpkgs-apps.json"),
        r#"{"version":1,"tars":{"demo":{"attr":"demo-pkg","name":"Demo App","version":"1.2"}}}"#,
    )
    .unwrap();
    crate::tar_ui::open_tar(&ui.apps, &good);
    let form = tar_form(&ui);
    assert!(form.use_alt.as_ref().unwrap().is_active());
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);

    // 7. Install, Library row, no auto-update switch, and Remove (with clean index).
    std::fs::write(dir.join("nixpkgs-apps.json"), r#"{"version":1}"#).unwrap();
    crate::tar_ui::open_tar(&ui.apps, &good);
    let form = tar_form(&ui);
    settle("install enabled", || {
        form.dialog.is_response_enabled("install")
    });
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let apps = gm_system::installed(&dir).unwrap();
    assert_eq!(apps.tars.len(), 1);
    assert_eq!(apps.tars[0].id, "demo");
    assert!(app_titles(&ui).contains(&"Demo App".to_string()));
    // F8: no auto-update switch for tar apps.
    let w: gtk::Widget = ui.window.clone().upcast();
    assert!(find_button(&w, "auto-update-demo").is_none());
    // Remove.
    ui.apps.last_outcome.replace(None);
    let rm = find_button(&w, "remove-demo").expect("Remove button on Library row");
    rm.emit_clicked();
    settle("remove dialog", || {
        ui.window
            .visible_dialog()
            .and_then(|d| d.downcast::<adw::AlertDialog>().ok())
            .and_then(|d| d.heading())
            .is_some_and(|h| h.contains("Remove"))
    });
    let d = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    d.emit_by_name::<()>("response", &[&"remove"]);
    assert!(finish(&ui).ok);
    settle("tar removed", || {
        gm_system::installed(&dir).unwrap().tars.is_empty()
    });

    // F8: sync_choices must never pin a tar app.
    let tar_entry = gm_core::apps::TarApp {
        id: "demo-tar-nopin".into(),
        name: "Demo Tar".into(),
        version: "1.0".into(),
        publisher: String::new(),
        summary: String::new(),
        file: "demo-tar-nopin-1.0.tar".into(),
        sha256: "0".repeat(64),
        size: 100,
        url: Some("https://github.com/example/demo".into()),
        mode: gm_core::apps::Mode::Patch,
        program: "demo".into(),
        menu: None,
    };
    ui.apps.apps.borrow_mut().upsert_tar(tar_entry);
    ui.apps.auto.borrow_mut().set("demo-tar-nopin", false);
    crate::pinned_ui::sync_choices(&ui.apps);
    assert!(!ui.apps.pinned.borrow().contains_key("demo-tar-nopin"));
}

/// A tar app as it's recorded in `apps.json`.
fn tar_entry(id: &str, version: &str, url: Option<&str>) -> gm_core::apps::TarApp {
    gm_core::apps::TarApp {
        id: id.into(),
        name: format!("Tar {id}"),
        version: version.into(),
        publisher: "Demo Co".into(),
        summary: String::new(),
        file: format!("{id}-{version}.tar"),
        sha256: "0".repeat(64),
        size: 100,
        url: url.map(String::from),
        mode: gm_core::apps::Mode::Patch,
        program: id.into(),
        menu: None,
    }
}

/// `o/r` on the stand-in GitHub published 2.0 with one Linux tar.
const TAR_2: &str = "https://github.com/o/r/releases/download/v2.0/demo-linux-x86_64.tar";

fn tar_apps(dir: &std::path::Path, tars: Vec<gm_core::apps::TarApp>) {
    let release = serde_json::json!([{
        "tag_name": "v2.0",
        "assets": [{ "name": "demo-linux-x86_64.tar", "browser_download_url": TAR_2 }],
    }])
    .to_string();
    let web = serde_json::json!({
        "https://api.github.com/repos/o/r/releases?per_page=10": release,
    });
    std::fs::write(dir.join("web.json"), web.to_string()).unwrap();
    let mut apps = gm_core::apps::Apps::default();
    for t in tars {
        apps.upsert_tar(t);
    }
    std::fs::write(dir.join("apps.json"), apps.to_json()).unwrap();
}

fn tar_kind(ap: &crate::app_page::AppPage) -> gm_core::page::KindRow {
    ap.model
        .borrow()
        .as_ref()
        .unwrap()
        .row(gm_core::page::Kind::Tar)
        .cloned()
        .unwrap()
}

/// M52 r2 G1, G2: **Update** keeps the link, the edited name, the chosen
/// program and "no menu entry", and records the release's version even when
/// the file names none.
#[gtk::test]
fn m52_a_tar_update_keeps_the_link_and_the_choices() {
    let old = "https://github.com/o/r/releases/download/v1.0/demo-linux-x86_64.tar";
    let (ui, _, dir) = window_with_apps_then("tar-update", "no-device\n", |dir| {
        let mut t = tar_entry("demo", "1.0", Some(old));
        t.name = "My demo".into();
        t.program = "beta".into();
        tar_apps(dir, vec![t]);
    });
    let elf = gm_core::tarapp::testing::elf_head(62);
    let download = tar_fixture(
        &dir,
        "demo-linux-x86_64.tar",
        &[
            ("d/alpha", 0o755, &elf),
            ("d/beta", 0o755, &elf),
            ("d/demo.png", 0o644, b"png"),
        ],
    );
    settle("the index", || ui.apps.search.index.borrow().is_some());
    crate::apps_page::check_updates(&ui.apps, true);
    settle("the check", || {
        ui.apps.tar_checks.borrow().contains_key("demo")
    });

    let ap = open_installed(&ui, "My demo");
    settle("the update", || {
        find_button(ap.kinds.upcast_ref(), "update-tar").is_some()
    });
    assert_eq!(
        tar_kind(&ap).state,
        gm_core::page::State::UpdateAvailable("2.0".into())
    );
    find_button(ap.kinds.upcast_ref(), "update-tar")
        .unwrap()
        .emit_clicked();
    let form = tar_form(&ui);
    assert_eq!(form.name_entry.text(), "My demo");
    assert_eq!(
        crate::tar_ui::selected_program(&form).as_deref(),
        Some("beta")
    );
    assert!(!form.menu_switch.as_ref().unwrap().is_active());
    assert_eq!(form.preview.info.version, "2.0");
    settle("install enabled", || {
        form.dialog.is_response_enabled("install")
    });
    form.dialog.emit_by_name::<()>("response", &[&"install"]);
    assert!(finish(&ui).ok);
    let t = gm_system::installed(&dir)
        .unwrap()
        .tar("demo")
        .cloned()
        .unwrap();
    assert_eq!((t.name.as_str(), t.version.as_str()), ("My demo", "2.0"));
    assert_eq!(t.program, "beta");
    assert_eq!(t.url.as_deref(), Some(TAR_2));
    assert!(t.menu.is_none());

    // Cancelled, the downloaded file goes and nothing changes.
    crate::tar_ui::download_and_open_tar(
        &ui.apps,
        "demo",
        "My demo",
        gm_core::appimage_update::Available {
            version: "3.0".into(),
            url: TAR_2.into(),
            file_name: "demo-linux-x86_64.tar".into(),
            sha256: None,
            sha1: None,
            sha512: None,
            size: None,
        },
    );
    let form = tar_form(&ui);
    assert!(download.exists());
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
    assert!(!download.exists());
    assert_eq!(
        gm_system::installed(&dir)
            .unwrap()
            .tar("demo")
            .unwrap()
            .version,
        "2.0"
    );
}

/// M52 r2 G2, G10: the app page's buttons, and an app whose version isn't
/// known.
#[gtk::test]
fn m52_a_tar_app_is_told_where_to_check() {
    let (ui, _, dir) = window_with_apps_then("tar-source", "no-device\n", |dir| {
        tar_apps(
            dir,
            vec![
                tar_entry("plain", "2.0", None),
                tar_entry(
                    "nameless",
                    gm_core::tarapp::UNKNOWN_VERSION,
                    Some("https://github.com/o/r"),
                ),
            ],
        );
    });
    settle("the index", || ui.apps.search.index.borrow().is_some());
    let ap = open_installed(&ui, "Tar plain");
    let has = |name: &str| find_button(ap.kinds.upcast_ref(), name);
    assert_eq!(tar_kind(&ap).deb_check, gm_core::page::DebCheck::Unknown);
    assert!(has("check-tar-now").is_none() && has("forget-tar-source").is_none());

    // Set where to check…: only a GitHub link can be saved.
    has("set-tar-source").unwrap().emit_clicked();
    settle("the source dialog", || ui.window.visible_dialog().is_some());
    let d = ui
        .window
        .visible_dialog()
        .and_downcast::<adw::AlertDialog>()
        .unwrap();
    let list = d
        .extra_child()
        .unwrap()
        .first_child()
        .and_downcast::<gtk::ListBox>()
        .unwrap();
    let entry = list
        .row_at_index(0)
        .and_downcast::<adw::EntryRow>()
        .unwrap();
    assert!(!d.is_response_enabled("save"));
    entry.set_text("https://example.org/o/r");
    assert!(!d.is_response_enabled("save"));
    entry.set_text("https://github.com/o/r");
    assert!(d.is_response_enabled("save"));
    d.emit_by_name::<()>("response", &[&"save"]);
    d.force_close();
    settle("the first check", || {
        ui.apps.note.label() == "Tar plain is up to date."
    });
    let saved = gm_system::deb_update::read_sources(&dir.join("deb-sources.json"));
    assert!(saved.contains_key("plain"));
    assert!(has("set-tar-source").is_none() && has("update-tar").is_none());

    // Check now, then Forget source.
    ui.apps.note.set_label("");
    has("check-tar-now").unwrap().emit_clicked();
    settle("the second check", || {
        ui.apps.note.label() == "Tar plain is up to date."
    });
    has("forget-tar-source").unwrap().emit_clicked();
    settle("the source is gone", || has("set-tar-source").is_some());
    assert!(gm_system::deb_update::read_sources(&dir.join("deb-sources.json")).is_empty());

    // An unknown version is said to be unknown, never "up to date".
    let t = ui.apps.apps.borrow().tar("nameless").cloned().unwrap();
    crate::tar_ui::check_tar_now(&ui.apps, t);
    settle("the third check", || {
        ui.apps.note.label()
            == "Tar nameless: Version 2.0 is out. Gimbal doesn't know which one you have."
    });
    assert!(ui.apps.tar_checks.borrow()["nameless"].available.is_some());
}

/// M52 r2 G4, G5, G6: the trial shown is always the chosen program's, the
/// switch names its command, and starts on when there's an icon.
#[gtk::test]
fn m52_the_trial_and_the_switch_follow_the_chosen_program() {
    let (ui, _, dir) = window_with_apps("tar-follow", "no-device\n");
    let elf = gm_core::tarapp::testing::elf_head(62);
    let two = tar_fixture(
        &dir,
        "pack-1.0.tar",
        &[("p/alpha", 0o755, &elf), ("p/beta", 0o755, &elf)],
    );
    crate::tar_ui::open_tar(&ui.apps, &two);
    let form = tar_form(&ui);
    settle("the first trial", || form.screen_done.get());
    let sub = || form.menu_switch.as_ref().unwrap().subtitle().unwrap();
    assert_eq!(sub(), "Adds a command");
    let names: Vec<String> = form
        .preview
        .info
        .candidates
        .iter()
        .map(|c| c.path.clone())
        .collect();

    // The guess is picked: its trial is already there.
    form.program_row.set_selected(1);
    assert!(form.screen_done.get());
    assert_eq!(sub(), format!("Adds the command `{}`", names[0]));
    // Away and straight back: the other's trial is dropped, not shown.
    form.program_row.set_selected(2);
    assert_eq!(sub(), format!("Adds the command `{}`", names[1]));
    form.program_row.set_selected(1);
    assert!(!form.screen_done.get());
    assert!(!form.dialog.is_response_enabled("install"));
    assert_eq!(form.trial_program.borrow().as_ref(), Some(&names[0]));
    settle("the trial again", || form.screen_done.get());
    assert_eq!(form.trial_program.borrow().as_ref(), Some(&names[0]));
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);

    let icon = tar_fixture(
        &dir,
        "chat-1.0.tar",
        &[("c/chat", 0o755, &elf), ("c/chat.png", 0o644, b"png")],
    );
    crate::tar_ui::open_tar(&ui.apps, &icon);
    let form = tar_form(&ui);
    assert!(form.menu_switch.as_ref().unwrap().is_active());
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);

    let browser = tar_fixture(
        &dir,
        "zen.tar",
        &[
            ("zen/zen", 0o755, &elf),
            (
                "zen/application.ini",
                0o644,
                b"[App]\nVendor=Mozilla\nName=Zen\nVersion=1.26b\n",
            ),
        ],
    );
    crate::tar_ui::open_tar(&ui.apps, &browser);
    let form = tar_form(&ui);
    assert!(form.menu_switch.is_none());
    form.dialog.emit_by_name::<()>("response", &[&"cancel"]);
}

/// What installs is the file that was shown and checked, also when another
/// one is put there, or the same one rewritten, while the preview is open.
#[gtk::test]
fn what_installs_is_the_file_that_was_previewed() {
    let (ui, _, dir) = window_with_apps("swapped", "no-device\n");
    let elf = gm_core::tarapp::testing::elf_head(62);
    let tar = |v: &str| {
        let (folder, file) = (format!("demo-{v}/demo"), format!("demo-{v}.tar"));
        tar_fixture(&dir, &file, &[(&folder, 0o755, &elf)])
    };
    let files = [
        (
            deb(&dir, "vibe", "2.0", "amd64", false),
            deb(&dir, "claude", "9.0", "amd64", false),
        ),
        (
            appimage(&dir, "org.example.Tool", "Example Tool", "2.4.1", 2),
            appimage(&dir, "org.example.Other", "Other", "9.0", 2),
        ),
        (tar("1.0"), tar("9.0")),
    ];
    let opened = dir.join("opened");
    let left = || std::fs::read_dir(&opened).map_or(0, |d| d.count());
    let dialog = |i: usize| match i {
        0 => ui.apps.preview.borrow().as_ref().map(|f| f.dialog.clone()),
        1 => ui
            .apps
            .appimage_preview
            .borrow()
            .as_ref()
            .map(|f| f.dialog.clone()),
        _ => ui.apps.tar_form.borrow().as_ref().map(|f| f.dialog.clone()),
    };
    for (i, (shown, other)) in files.iter().enumerate() {
        let install = if i == 1 { "add" } else { "install" };
        let bytes = std::fs::read(shown).unwrap();
        for in_place in [false, true] {
            std::fs::write(shown, &bytes).unwrap();
            crate::apps_page::open_file(&ui.apps, shown);
            settle("the preview", || dialog(i).is_some());
            if in_place {
                std::fs::write(shown, std::fs::read(other).unwrap()).unwrap();
            } else {
                let new = shown.with_extension("new");
                std::fs::copy(other, &new).unwrap();
                std::fs::rename(&new, shown).unwrap();
            }
            let d = dialog(i).unwrap();
            settle("the check", || d.is_response_enabled(install));
            ui.apps.last_outcome.replace(None);
            d.emit_by_name::<()>("response", &[&install]);
            assert!(finish(&ui).ok);
            assert!(
                std::fs::read(dir.join("received")).unwrap() == bytes,
                "{} (in place: {in_place}): not the file that was shown",
                shown.display()
            );
            settle("its copy to go", || left() == 0);
        }
        // Cancelled, the copy goes too, and the person's file stays.
        crate::apps_page::open_file(&ui.apps, shown);
        settle("the preview", || dialog(i).is_some());
        assert_eq!(left(), 1);
        dialog(i)
            .unwrap()
            .emit_by_name::<()>("response", &[&"cancel"]);
        settle("its copy to go", || left() == 0);
        assert!(shown.exists());
    }
}
