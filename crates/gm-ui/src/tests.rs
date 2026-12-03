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
    let ui = window::build(&app, Source::Fake(path.clone()));
    ui.window.present();
    settle("the first read", || ui.wifi.model.borrow().wifi.is_some());
    (ui, path)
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
