// SPDX-License-Identifier: GPL-3.0-or-later
//! The Wi-Fi page (gimbal-manager-prompts/SCOPE.md, M1): the Wi-Fi switch,
//! the networks in range, saved networks out of range, and the dialogs that
//! join a network: a password, the eduroam form (scope G4), or a hidden
//! network by name. Everything goes through `gm-network`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::settings::{self, Ca, Enterprise, Inner, Join, Method};
use gm_core::wifi::{self, Network, Saved, Security};
use gm_network::{Source, State, Target};

/// How often the page reads NetworkManager again while it is shown.
const REFRESH: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Model {
    pub wifi: Option<State>,
    /// A join is running.
    pub busy: bool,
    refreshing: bool,
    /// The last join's failure, shown until the next join.
    pub error: Option<String>,
    /// The last join's success.
    pub status: Option<String>,
    /// The switch is being set from NetworkManager, not by the user.
    filling: bool,
}

/// The widgets of the open eduroam form, for the handlers and the tests.
pub struct EnterpriseForm {
    pub dialog: adw::AlertDialog,
    pub user: adw::EntryRow,
    pub password: adw::PasswordEntryRow,
    pub method: adw::ComboRow,
    pub inner: adw::ComboRow,
    pub anonymous: adw::EntryRow,
    pub domain: adw::EntryRow,
    pub ca: adw::ComboRow,
    pub cert_row: adw::ActionRow,
    pub warning: gtk::Label,
    pub hint: gtk::Label,
    pub problem: gtk::Label,
    /// The chosen certificate file: its name and DER bytes.
    pub cert: RefCell<Option<(String, Vec<u8>)>>,
    ssid: Vec<u8>,
    ap_path: Option<String>,
}

/// The widgets of the open password or hidden-network dialog.
pub struct SimpleForm {
    pub dialog: adw::AlertDialog,
    pub name: Option<adw::EntryRow>,
    pub security: Option<adw::ComboRow>,
    pub password: adw::PasswordEntryRow,
}

pub struct WifiPage {
    pub root: adw::PreferencesPage,
    pub switch: adw::SwitchRow,
    pub note: gtk::Label,
    pub networks: gtk::ListBox,
    pub saved_group: adw::PreferencesGroup,
    pub saved_list: gtk::ListBox,
    pub rescan: gtk::Button,
    pub hidden: gtk::Button,
    pub model: RefCell<Model>,
    pub enterprise: RefCell<Option<Rc<EnterpriseForm>>>,
    pub simple: RefCell<Option<Rc<SimpleForm>>>,
    pub source: Source,
    timer: RefCell<Option<glib::SourceId>>,
}

fn boxed_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list
}

pub fn build(source: Source) -> Rc<WifiPage> {
    let switch = adw::SwitchRow::builder().title("Wi-Fi").build();
    let top = adw::PreferencesGroup::new();
    top.add(&switch);

    let rescan = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Scan again")
        .valign(gtk::Align::Center)
        .build();
    rescan.add_css_class("flat");
    let hidden = gtk::Button::builder()
        .label("Hidden network…")
        .valign(gtk::Align::Center)
        .build();
    hidden.add_css_class("flat");
    let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    suffix.append(&hidden);
    suffix.append(&rescan);

    let note = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .margin_bottom(6)
        .build();
    let networks = boxed_list();
    let group = adw::PreferencesGroup::builder()
        .title("Networks")
        .header_suffix(&suffix)
        .build();
    group.add(&note);
    group.add(&networks);

    let saved_list = boxed_list();
    let saved_group = adw::PreferencesGroup::builder()
        .title("Saved, not in range")
        .visible(false)
        .build();
    saved_group.add(&saved_list);

    let root = adw::PreferencesPage::new();
    root.add(&top);
    root.add(&group);
    root.add(&saved_group);

    let page = Rc::new(WifiPage {
        root,
        switch,
        note,
        networks,
        saved_group,
        saved_list,
        rescan,
        hidden,
        model: RefCell::default(),
        enterprise: RefCell::default(),
        simple: RefCell::default(),
        source,
        timer: RefCell::default(),
    });

    let p = page.clone();
    page.switch.connect_active_notify(move |s| {
        if p.model.borrow().filling {
            return;
        }
        let on = s.is_active();
        let p = p.clone();
        glib::spawn_future_local(async move {
            if let Err(e) = gm_network::set_enabled(&p.source, on).await {
                p.model.borrow_mut().error = Some(format!("Couldn't switch Wi-Fi: {e}"));
            }
            refresh(&p, on);
        });
    });
    let p = page.clone();
    page.rescan.connect_clicked(move |_| refresh(&p, true));
    let p = page.clone();
    page.hidden.connect_clicked(move |_| open_hidden(&p));
    page
}

/// The window is shown: read the list now (asking the card to scan) and
/// every REFRESH.
pub fn start(page: &Rc<WifiPage>) {
    refresh(page, true);
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_local(REFRESH, move || {
        let Some(p) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if !p.model.borrow().busy {
            refresh(&p, false);
        }
        glib::ControlFlow::Continue
    });
    if let Some(old) = page.timer.replace(Some(id)) {
        old.remove();
    }
}

pub fn stop(page: &Rc<WifiPage>) {
    if let Some(id) = page.timer.take() {
        id.remove();
    }
}

/// Reads NetworkManager again and redraws. Skipped while a read is running.
pub fn refresh(page: &Rc<WifiPage>, rescan: bool) {
    {
        let mut m = page.model.borrow_mut();
        if m.refreshing {
            return;
        }
        m.refreshing = true;
    }
    if rescan && !page.model.borrow().busy {
        page.rescan.set_sensitive(false);
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        let result = gm_network::state(&p.source, rescan).await;
        p.rescan.set_sensitive(true);
        {
            let mut m = p.model.borrow_mut();
            m.refreshing = false;
            match result {
                Ok(state) => m.wifi = Some(state),
                Err(e) => m.error = Some(format!("Couldn't read the Wi-Fi networks: {e}")),
            }
        }
        if !p.model.borrow().busy {
            fill(&p);
        }
    });
}

fn set_note(page: &WifiPage, text: Option<&str>, error: bool) {
    match text {
        Some(t) if !t.is_empty() => {
            page.note.set_label(t);
            page.note.set_visible(true);
        }
        _ => page.note.set_visible(false),
    }
    if error {
        page.note.add_css_class("error");
        page.note.remove_css_class("dim-label");
    } else {
        page.note.remove_css_class("error");
        page.note.add_css_class("dim-label");
    }
}

fn clear(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

/// Redraws the page from the model.
pub fn fill(page: &Rc<WifiPage>) {
    let (state, error, status) = {
        let m = page.model.borrow();
        (m.wifi.clone(), m.error.clone(), m.status.clone())
    };
    let Some(state) = state else {
        set_note(page, error.as_deref(), true);
        return;
    };
    page.model.borrow_mut().filling = true;
    page.switch.set_active(state.enabled);
    page.model.borrow_mut().filling = false;
    page.switch.set_sensitive(!state.no_device);
    page.rescan.set_visible(state.enabled && !state.no_device);
    page.hidden.set_visible(state.enabled && !state.no_device);

    clear(&page.networks);
    for n in &state.lists.in_range {
        page.networks.append(&network_row(page, n));
    }
    page.networks.set_visible(!state.lists.in_range.is_empty());

    clear(&page.saved_list);
    for s in &state.lists.out_of_range {
        let row = adw::ActionRow::builder()
            .title(s.name())
            .subtitle("Not in range")
            .use_markup(false)
            .build();
        row.add_suffix(&saved_menu(page, s));
        page.saved_list.append(&row);
    }
    page.saved_group
        .set_visible(!state.lists.out_of_range.is_empty());

    if let Some(e) = error {
        set_note(page, Some(&e), true);
    } else if state.no_device {
        set_note(
            page,
            Some("This computer has no Wi-Fi card. A network cable works without any setup."),
            false,
        );
    } else if !state.enabled {
        set_note(page, Some("Wi-Fi is off."), false);
    } else if state.lists.in_range.is_empty() {
        set_note(
            page,
            Some("No networks found yet. Scan again in a moment."),
            false,
        );
    } else {
        set_note(page, status.as_deref(), false);
    }
}

fn network_row(page: &Rc<WifiPage>, n: &Network) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(&n.name)
        .subtitle(wifi::subtitle(n))
        .use_markup(false)
        .activatable(n.security.supported() && !n.connected)
        .build();
    row.add_css_class("network");
    row.add_prefix(&gtk::Image::from_icon_name(wifi::signal_icon(n.strength)));
    if n.connected {
        row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
    }
    if n.security.secured() {
        let lock = gtk::Image::from_icon_name("changes-prevent-symbolic");
        lock.add_css_class("dim-label");
        row.add_suffix(&lock);
    }
    if let Some(saved) = &n.saved {
        row.add_suffix(&saved_menu(page, saved));
    }
    let p = page.clone();
    let network = n.clone();
    row.connect_activated(move |_| choose(&p, &network));
    row
}

/// The ⋮ menu of a saved network: Connect automatically, and Forget.
fn saved_menu(page: &Rc<WifiPage>, saved: &Saved) -> gtk::MenuButton {
    let auto = gtk::Switch::builder()
        .active(saved.autoconnect)
        .valign(gtk::Align::Center)
        .build();
    let auto_line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let auto_label = gtk::Label::builder()
        .label("Connect automatically")
        .hexpand(true)
        .xalign(0.0)
        .build();
    auto_line.append(&auto_label);
    auto_line.append(&auto);
    let forget_button = gtk::Button::builder().label("Forget this network").build();
    forget_button.add_css_class("destructive-action");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    content.set_margin_start(6);
    content.set_margin_end(6);
    content.append(&auto_line);
    content.append(&forget_button);
    let popover = gtk::Popover::builder().child(&content).build();
    let menu = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text("Saved network")
        .valign(gtk::Align::Center)
        .popover(&popover)
        .build();
    menu.add_css_class("flat");

    let p = page.clone();
    let s = saved.clone();
    auto.connect_active_notify(move |sw| set_autoconnect(&p, &s, sw.is_active()));
    let p = page.clone();
    let s = saved.clone();
    let pop = popover.clone();
    forget_button.connect_clicked(move |_| {
        pop.popdown();
        forget(&p, &s);
    });
    menu
}

pub fn set_autoconnect(page: &Rc<WifiPage>, saved: &Saved, on: bool) {
    let p = page.clone();
    let s = saved.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = gm_network::set_autoconnect(&p.source, &s, on).await {
            p.model.borrow_mut().error = Some(e);
        }
        refresh(&p, false);
    });
}

pub fn forget(page: &Rc<WifiPage>, saved: &Saved) {
    let p = page.clone();
    let s = saved.clone();
    glib::spawn_future_local(async move {
        let result = gm_network::forget(&p.source, &s).await;
        {
            let mut m = p.model.borrow_mut();
            match result {
                Ok(()) => {
                    m.error = None;
                    m.status = Some(format!("Forgot “{}”.", s.name()));
                }
                Err(e) => m.error = Some(e),
            }
        }
        refresh(&p, false);
    });
}

/// A click on a network: join it, asking for what it needs first.
pub fn choose(page: &Rc<WifiPage>, n: &Network) {
    if page.model.borrow().busy || n.connected || !n.security.supported() {
        return;
    }
    if let Some(saved) = &n.saved {
        join(page, Target::Saved(saved.clone()));
        return;
    }
    let target = |join| Target::New {
        ssid: n.name.as_bytes().to_vec(),
        ap_path: Some(n.ap_path.clone()),
        join,
    };
    match n.security {
        Security::Open => join(page, target(Join::Open)),
        Security::Owe => join(page, target(Join::Owe)),
        Security::Psk | Security::Sae => open_password(page, n),
        Security::Enterprise => {
            open_enterprise(page, n.name.as_bytes().to_vec(), Some(n.ap_path.clone()))
        }
        Security::Wep => {}
    }
}

/// Runs a join and shows how it went.
pub fn join(page: &Rc<WifiPage>, target: Target) {
    let name = target.name();
    {
        let mut m = page.model.borrow_mut();
        m.busy = true;
        m.error = None;
        m.status = None;
    }
    page.networks.set_sensitive(false);
    page.saved_list.set_sensitive(false);
    page.hidden.set_sensitive(false);
    set_note(page, Some(&format!("Connecting to “{name}”…")), false);
    let p = page.clone();
    glib::spawn_future_local(async move {
        let result = gm_network::connect(&p.source, &target).await;
        drop(target);
        {
            let mut m = p.model.borrow_mut();
            m.busy = false;
            match result {
                Ok(()) => m.status = Some(format!("Connected to “{name}”.")),
                Err(e) => m.error = Some(e),
            }
        }
        p.networks.set_sensitive(true);
        p.saved_list.set_sensitive(true);
        p.hidden.set_sensitive(true);
        fill(&p);
        refresh(&p, false);
    });
}

fn form_list() -> gtk::ListBox {
    let list = boxed_list();
    list.set_margin_top(6);
    list
}

fn small_label(css: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    label.add_css_class(css);
    label.add_css_class("caption");
    label
}

fn present(page: &WifiPage, dialog: &adw::AlertDialog) {
    let parent = page.root.root();
    dialog.present(parent.as_ref());
}

/// The password dialog of a WPA/WPA2/WPA3 personal network.
fn open_password(page: &Rc<WifiPage>, n: &Network) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Connect to “{}”", n.name))
        .body("Type the Wi-Fi password.")
        .default_response("connect")
        .close_response("cancel")
        .build();
    let password = adw::PasswordEntryRow::builder()
        .title("Password")
        .activates_default(true)
        .build();
    let list = form_list();
    list.append(&password);
    dialog.set_extra_child(Some(&list));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("connect", "Connect");
    dialog.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("connect", false);
    let d = dialog.clone();
    password.connect_changed(move |e| {
        d.set_response_enabled("connect", wifi::check_password(&e.text()).is_ok());
    });
    let form = Rc::new(SimpleForm {
        dialog: dialog.clone(),
        name: None,
        security: None,
        password,
    });
    let p = page.clone();
    let f = form.clone();
    let network = n.clone();
    dialog.connect_response(None, move |_, response| {
        if response == "connect" {
            let password = f.password.text().to_string();
            // Only the D-Bus call keeps the password from here on.
            f.password.set_text("");
            join(
                &p,
                Target::New {
                    ssid: network.name.as_bytes().to_vec(),
                    ap_path: Some(network.ap_path.clone()),
                    join: Join::Personal {
                        security: network.security,
                        password,
                    },
                },
            );
        }
        p.simple.replace(None);
    });
    page.simple.replace(Some(form));
    present(page, &dialog);
}

const HIDDEN_SECURITY: [&str; 4] = [
    "Open",
    "WPA/WPA2 personal",
    "WPA3 personal",
    "School or work login (eduroam)",
];

/// "Hidden network…": a name and its security, then a password or the
/// eduroam form.
pub fn open_hidden(page: &Rc<WifiPage>) {
    let dialog = adw::AlertDialog::builder()
        .heading("Connect to a hidden network")
        .body(
            "Hidden networks don't show in the list. Type the name exactly as it was given to you.",
        )
        .default_response("connect")
        .close_response("cancel")
        .build();
    let name = adw::EntryRow::builder().title("Network name").build();
    let security = adw::ComboRow::builder()
        .title("Security")
        .model(&gtk::StringList::new(&HIDDEN_SECURITY))
        .selected(1)
        .build();
    let password = adw::PasswordEntryRow::builder()
        .title("Password")
        .activates_default(true)
        .build();
    let list = form_list();
    list.append(&name);
    list.append(&security);
    list.append(&password);
    dialog.set_extra_child(Some(&list));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("connect", "Connect");
    dialog.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("connect", false);

    let form = Rc::new(SimpleForm {
        dialog: dialog.clone(),
        name: Some(name.clone()),
        security: Some(security.clone()),
        password: password.clone(),
    });
    let update = {
        let f = form.clone();
        move || {
            let kind = f.security.as_ref().map_or(0, |s| s.selected());
            let personal = kind == 1 || kind == 2;
            f.password.set_visible(personal);
            f.dialog
                .set_response_label("connect", if kind == 3 { "Continue" } else { "Connect" });
            let name_ok = f
                .name
                .as_ref()
                .is_some_and(|n| wifi::check_name(&n.text()).is_ok());
            let password_ok = !personal || wifi::check_password(&f.password.text()).is_ok();
            f.dialog
                .set_response_enabled("connect", name_ok && password_ok);
        }
    };
    update();
    let u = update.clone();
    name.connect_changed(move |_| u());
    let u = update.clone();
    password.connect_changed(move |_| u());
    security.connect_selected_notify(move |_| update());

    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.simple.replace(None);
        if response != "connect" {
            return;
        }
        let ssid = f
            .name
            .as_ref()
            .map(|n| n.text().trim().as_bytes().to_vec())
            .unwrap_or_default();
        let password = f.password.text().to_string();
        f.password.set_text("");
        let join_kind = match f.security.as_ref().map_or(0, |s| s.selected()) {
            0 => Join::Open,
            1 => Join::Personal {
                security: Security::Psk,
                password,
            },
            2 => Join::Personal {
                security: Security::Sae,
                password,
            },
            _ => {
                open_enterprise(&p, ssid, None);
                return;
            }
        };
        join(
            &p,
            Target::New {
                ssid,
                ap_path: None,
                join: join_kind,
            },
        );
    });
    page.simple.replace(Some(form));
    present(page, &dialog);
}

const METHODS: [&str; 2] = ["PEAP", "TTLS"];
const INNERS: [&str; 2] = ["MSCHAPv2", "PAP"];
const CAS: [&str; 3] = ["System list", "School's certificate file", "Don't check"];

impl EnterpriseForm {
    /// The form as gm-core's `Enterprise`.
    pub fn read(&self) -> Enterprise {
        let ca = match self.ca.selected() {
            0 => Ca::System,
            1 => match self.cert.borrow().as_ref() {
                Some((name, der)) => Ca::Certificate {
                    name: name.clone(),
                    der: der.clone(),
                },
                None => Ca::Certificate {
                    name: String::new(),
                    der: Vec::new(),
                },
            },
            _ => Ca::DontCheck,
        };
        Enterprise {
            user: self.user.text().to_string(),
            password: self.password.text().to_string(),
            method: if self.method.selected() == 1 {
                Method::Ttls
            } else {
                Method::Peap
            },
            inner: if self.inner.selected() == 1 {
                Inner::Pap
            } else {
                Inner::Mschapv2
            },
            anonymous: self.anonymous.text().to_string(),
            domain: self.domain.text().to_string(),
            ca,
        }
    }

    /// Re-checks the form: Connect, the hint, the problem and the warning.
    pub fn update(&self) {
        let e = self.read();
        let check = e.check();
        self.dialog.set_response_enabled("connect", check.is_ok());
        let required_missing = e.user.trim().is_empty() || e.password.is_empty();
        match &check {
            Err(problem) if !required_missing => {
                self.problem.set_label(problem);
                self.problem.set_visible(true);
            }
            _ => self.problem.set_visible(false),
        }
        match (e.anonymous_identity(), e.server_domain()) {
            (Some(anonymous), Some(domain)) => {
                self.hint.set_label(&format!(
                    "Gimbal signs in as {anonymous} first, so your name stays private, and checks that the network's server belongs to {domain}. Change these under Advanced if your school says so."
                ));
                self.hint.set_visible(true);
            }
            _ => self.hint.set_visible(false),
        }
        self.cert_row.set_visible(self.ca.selected() == 1);
        self.warning.set_visible(self.ca.selected() == 2);
    }

    /// Takes a certificate file's contents (the file chooser, or a test).
    pub fn set_certificate(&self, name: &str, bytes: &[u8]) {
        match settings::certificate_der(bytes) {
            Ok(der) => {
                self.cert.replace(Some((name.to_string(), der)));
                self.cert_row.set_subtitle(name);
            }
            Err(e) => {
                self.cert.replace(None);
                self.cert_row.set_subtitle(&e);
            }
        }
        self.update();
    }
}

/// The eduroam form, for any school or work login (WPA enterprise).
pub fn open_enterprise(page: &Rc<WifiPage>, ssid: Vec<u8>, ap_path: Option<String>) {
    let name = String::from_utf8_lossy(&ssid).to_string();
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Sign in to “{name}”"))
        .body("Use the email or user name and password your school or work gave you.")
        .default_response("connect")
        .close_response("cancel")
        .build();
    let user = adw::EntryRow::builder().title("Email or user name").build();
    let password = adw::PasswordEntryRow::builder()
        .title("Password")
        .activates_default(true)
        .build();
    let list = form_list();
    list.append(&user);
    list.append(&password);

    let method = adw::ComboRow::builder()
        .title("Method")
        .model(&gtk::StringList::new(&METHODS))
        .build();
    let inner = adw::ComboRow::builder()
        .title("Inner method")
        .model(&gtk::StringList::new(&INNERS))
        .build();
    let anonymous = adw::EntryRow::builder()
        .title("Anonymous identity (empty: automatic)")
        .build();
    let domain = adw::EntryRow::builder()
        .title("Server domain (empty: from your email)")
        .build();
    let ca = adw::ComboRow::builder()
        .title("Check the server against")
        .model(&gtk::StringList::new(&CAS))
        .build();
    let choose_file = gtk::Button::builder()
        .label("Choose…")
        .valign(gtk::Align::Center)
        .build();
    let cert_row = adw::ActionRow::builder()
        .title("Certificate file")
        .subtitle("None chosen")
        .visible(false)
        .build();
    cert_row.add_suffix(&choose_file);
    let advanced = adw::ExpanderRow::builder().title("Advanced").build();
    for row in [
        method.upcast_ref::<gtk::Widget>(),
        inner.upcast_ref(),
        anonymous.upcast_ref(),
        domain.upcast_ref(),
        ca.upcast_ref(),
        cert_row.upcast_ref(),
    ] {
        advanced.add_row(row);
    }
    let advanced_list = form_list();
    advanced_list.append(&advanced);

    let hint = small_label("dim-label");
    let problem = small_label("error");
    let warning = small_label("warning");
    warning.set_label(
        "Without a check, anyone nearby could pretend to be this network and see your password.",
    );
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&list);
    content.append(&hint);
    content.append(&advanced_list);
    content.append(&warning);
    content.append(&problem);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("connect", "Connect");
    dialog.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("connect", false);

    let form = Rc::new(EnterpriseForm {
        dialog: dialog.clone(),
        user,
        password,
        method,
        inner,
        anonymous,
        domain,
        ca,
        cert_row,
        warning,
        hint,
        problem,
        cert: RefCell::default(),
        ssid,
        ap_path,
    });
    for entry in [
        form.user.upcast_ref::<gtk::Editable>(),
        form.password.upcast_ref(),
        form.anonymous.upcast_ref(),
        form.domain.upcast_ref(),
    ] {
        let f = Rc::downgrade(&form);
        entry.connect_changed(move |_| {
            if let Some(f) = f.upgrade() {
                f.update();
            }
        });
    }
    for combo in [&form.method, &form.inner, &form.ca] {
        let f = Rc::downgrade(&form);
        combo.connect_selected_notify(move |_| {
            if let Some(f) = f.upgrade() {
                f.update();
            }
        });
    }
    let f = Rc::downgrade(&form);
    choose_file.connect_clicked(move |button| {
        let Some(f) = f.upgrade() else {
            return;
        };
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Certificates"));
        for pattern in ["*.pem", "*.crt", "*.cer", "*.der"] {
            filter.add_pattern(pattern);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Choose your school's certificate")
            .filters(&filters)
            .build();
        let parent = button.root().and_downcast::<gtk::Window>();
        glib::spawn_future_local(async move {
            let Ok(file) = chooser.open_future(parent.as_ref()).await else {
                return;
            };
            let name = file
                .basename()
                .map(|b| b.to_string_lossy().to_string())
                .unwrap_or_default();
            match file.load_contents_future().await {
                Ok((bytes, _)) => f.set_certificate(&name, &bytes),
                Err(e) => f.cert_row.set_subtitle(e.message()),
            }
        });
    });
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.enterprise.replace(None);
        if response != "connect" {
            return;
        }
        let e = f.read();
        // Only the D-Bus call keeps the password from here on.
        f.password.set_text("");
        if e.check().is_err() {
            return;
        }
        join(
            &p,
            Target::New {
                ssid: f.ssid.clone(),
                ap_path: f.ap_path.clone(),
                join: Join::Enterprise(e),
            },
        );
    });
    form.update();
    page.enterprise.replace(Some(form));
    present(page, &dialog);
}
