// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sharing (gimbal-manager-prompts/M21-sharing.md): this
//! computer, remote login (SSH), shared folders (Samba) and remote desktop
//! (Sunshine + Moonlight).
//!
//! - The three switches and the sharing password are gimbald's
//!   (`SetSharing`, `SetSharingPassword`): a password, then a rebuild.
//! - SSH keys and shared folders are the person's own (no password).
//! - Sunshine's credentials are generated once and kept in the keyring; the
//!   page pairs and forgets devices through its API.
//!
//! The stand-in (`apps_page::Source::Fake`) reads `sharing-state.json`,
//! `hostname` and `sharing-addresses` in its folder, keeps keys in
//! `ssh/authorized_keys`, shares in `usershares` (`net usershare info`'s
//! form), Sunshine's devices in `sunshine-waiting.json` and
//! `sunshine-paired.json` (the PIN it takes in `sunshine-pin`), and records
//! calls in `sharing-calls`. `sharing-fails` makes the next change fail with
//! its text.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::sharing::{self as sh, Paired, Share, SharingFile, State, Waiting};
use gm_core::users::Secret;
use gm_system::sharing as ss;

use crate::apps_page::{self, AppsPage, Job, Source};

pub struct SharingPage {
    pub root: gtk::Widget,
    pub apps: Rc<AppsPage>,
    fake: Option<PathBuf>,
    pub name: adw::ActionRow,
    pub change_name: gtk::Button,
    pub addresses: adw::ActionRow,
    pub firewall: adw::ActionRow,
    pub ssh: adw::SwitchRow,
    pub connect: adw::ActionRow,
    pub keys_group: adw::PreferencesGroup,
    pub keys: RefCell<Vec<(String, adw::ActionRow, gtk::Button)>>,
    pub add_key: adw::ButtonRow,
    pub folders: adw::SwitchRow,
    pub folders_group: adw::PreferencesGroup,
    pub set_password: gtk::Button,
    pub shares: RefCell<Vec<(Share, adw::ActionRow, gtk::DropDown, gtk::Button)>>,
    pub add_folder: adw::ButtonRow,
    pub desktop: adw::SwitchRow,
    pub desktop_group: adw::PreferencesGroup,
    pub pair: adw::ButtonRow,
    pub paired: RefCell<Vec<(Paired, adw::ActionRow, gtk::Button)>>,
    pub web: gtk::Button,
    pub status: gtk::Label,
    pub dialog: RefCell<Option<Rc<Dialog>>>,
    pub state: Cell<State>,
    filling: Cell<bool>,
}

/// The page's one open dialog: Add a key, Set sharing password or Pair a
/// device.
pub struct Dialog {
    pub dialog: adw::Dialog,
    pub entry: gtk::Entry,
    pub second: gtk::Entry,
    pub error: gtk::Label,
    pub ok: gtk::Button,
    pub waiting: RefCell<Vec<Waiting>>,
    pub waiting_label: gtk::Label,
    timer: RefCell<Option<glib::SourceId>>,
}

fn group(title: &str, description: &str) -> adw::PreferencesGroup {
    adw::PreferencesGroup::builder()
        .title(title)
        .description(description)
        .build()
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    b.set_widget_name(name);
    b
}

pub fn build(apps: Rc<AppsPage>) -> Rc<SharingPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };

    // This computer.
    let computer = adw::PreferencesGroup::builder()
        .title("This computer")
        .build();
    let change_name = button("Change name…", "sh-change-name");
    let name = adw::ActionRow::builder()
        .title("Name")
        .use_markup(false)
        .build();
    name.add_suffix(&change_name);
    let addresses = adw::ActionRow::builder()
        .title("Addresses")
        .use_markup(false)
        .build();
    let firewall = adw::ActionRow::builder()
        .title("Firewall")
        .use_markup(false)
        .build();
    for r in [&name, &addresses, &firewall] {
        computer.add(r);
    }

    // Remote login.
    let login = group("Remote login", sh::SSH_NOTE);
    let ssh = adw::SwitchRow::builder()
        .title("Remote login (SSH)")
        .build();
    ssh.set_widget_name("sh-ssh");
    let connect = adw::ActionRow::builder()
        .title("Connect with")
        .use_markup(false)
        .subtitle_selectable(true)
        .build();
    login.add(&ssh);
    login.add(&connect);
    let keys_group = group("Your keys", "The public keys that may log in as you.");
    let add_key = adw::ButtonRow::builder()
        .title("Add a key…")
        .start_icon_name("list-add-symbolic")
        .build();
    add_key.set_widget_name("sh-add-key");
    keys_group.add(&add_key);

    // Shared folders.
    let folders_top = group("Shared folders", sh::FOLDERS_NOTE);
    let folders = adw::SwitchRow::builder()
        .title("Share folders on this network")
        .build();
    folders.set_widget_name("sh-folders");
    folders_top.add(&folders);
    let folders_group = adw::PreferencesGroup::new();
    let set_password = button("Set…", "sh-set-password");
    let password = adw::ActionRow::builder()
        .title("Sharing password")
        .subtitle("Other computers ask for your name and this password.")
        .build();
    password.add_suffix(&set_password);
    folders_group.add(&password);
    let add_folder = adw::ButtonRow::builder()
        .title("Share a folder…")
        .start_icon_name("list-add-symbolic")
        .build();
    add_folder.set_widget_name("sh-add-folder");
    folders_group.add(&add_folder);

    // Remote desktop.
    let desktop_top = group("Remote desktop", sh::DESKTOP_NOTE);
    let desktop = adw::SwitchRow::builder()
        .title("Remote desktop (Sunshine)")
        .build();
    desktop.set_widget_name("sh-desktop");
    desktop_top.add(&desktop);
    let desktop_group = group("Paired devices", "Devices that may stream this screen.");
    let pair = adw::ButtonRow::builder()
        .title("Pair a device…")
        .start_icon_name("list-add-symbolic")
        .build();
    pair.set_widget_name("sh-pair");
    desktop_group.add(&pair);
    let web = button("Open…", "sh-web");
    let web_row = adw::ActionRow::builder()
        .title("Sunshine's own settings")
        .subtitle("Video quality, apps to stream and more, in your browser")
        .build();
    web_row.add_suffix(&web);
    desktop_group.add(&web_row);

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("error");
    status.set_widget_name("sh-status");
    let status_group = adw::PreferencesGroup::new();
    status_group.add(&status);

    let page = adw::PreferencesPage::new();
    for g in [
        &status_group,
        &computer,
        &login,
        &keys_group,
        &folders_top,
        &folders_group,
        &desktop_top,
        &desktop_group,
    ] {
        page.add(g);
    }
    let sp = Rc::new(SharingPage {
        root: page.upcast(),
        apps,
        fake,
        name,
        change_name,
        addresses,
        firewall,
        ssh,
        connect,
        keys_group,
        keys: RefCell::default(),
        add_key,
        folders,
        folders_group,
        set_password,
        shares: RefCell::default(),
        add_folder,
        desktop,
        desktop_group,
        pair,
        paired: RefCell::default(),
        web,
        status,
        dialog: RefCell::default(),
        state: Cell::new(State::default()),
        filling: Cell::new(false),
    });
    sp.change_name.connect_clicked(|b| {
        let _ = b.activate_action("app.time", None);
    });
    let p = sp.clone();
    sp.ssh
        .connect_active_notify(move |s| switched(&p, "ssh", s.is_active()));
    let p = sp.clone();
    sp.folders
        .connect_active_notify(move |s| switched(&p, "folders", s.is_active()));
    let p = sp.clone();
    sp.desktop
        .connect_active_notify(move |s| switched(&p, "remote-desktop", s.is_active()));
    let p = sp.clone();
    sp.add_key.connect_activated(move |_| open_key_dialog(&p));
    let p = sp.clone();
    sp.set_password
        .connect_clicked(move |_| open_password_dialog(&p));
    let p = sp.clone();
    sp.add_folder.connect_activated(move |_| choose_folder(&p));
    let p = sp.clone();
    sp.pair.connect_activated(move |_| open_pair_dialog(&p));
    let p = sp.clone();
    sp.web.connect_clicked(move |_| open_web(&p));
    let p = sp.clone();
    sp.root.connect_map(move |_| refresh(&p));
    sp
}

fn say(page: &SharingPage, text: &str) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
}

fn calls(page: &SharingPage, line: &str) {
    if let Some(dir) = &page.fake {
        let _ = apps_page::append_line(&dir.join("sharing-calls"), line);
    }
}

fn fake_fail(page: &SharingPage) -> Result<(), String> {
    if let Some(dir) = &page.fake
        && let Ok(t) = std::fs::read_to_string(dir.join("sharing-fails"))
    {
        let _ = std::fs::remove_file(dir.join("sharing-fails"));
        return Err(t.trim().to_string());
    }
    Ok(())
}

fn read_state(page: &SharingPage) -> State {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("sharing-state.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
        None => ss::state(),
    }
}

fn hostname(page: &SharingPage) -> String {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("hostname"))
            .map(|t| t.trim().to_string())
            .unwrap_or_else(|_| "gimbal".into()),
        None => ss::hostname(),
    }
}

fn addresses(page: &SharingPage) -> Vec<String> {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("sharing-addresses"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect(),
        None => ss::addresses(),
    }
}

fn keys_path(page: &SharingPage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("ssh").join("authorized_keys"),
        None => ss::keys_path(),
    }
}

fn sharing_file(page: &SharingPage) -> SharingFile {
    let path = match &page.fake {
        Some(dir) => dir.join(sh::FILE_NAME),
        None => PathBuf::from("/etc/nixos").join(sh::FILE_NAME),
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| SharingFile::parse(&t).ok())
        .unwrap_or_default()
}

fn user_name() -> String {
    glib::user_name().to_string_lossy().into_owned()
}

/// Shows what's in effect (read again each time the page is shown).
pub fn refresh(page: &Rc<SharingPage>) {
    let st = read_state(page);
    page.state.set(st);
    let host = hostname(page);
    page.name
        .set_subtitle(&format!("{host} · {}", sh::local_name(&host)));
    let a = addresses(page);
    page.addresses.set_subtitle(&if a.is_empty() {
        "Not connected to a network".to_string()
    } else {
        a.join(", ")
    });
    page.firewall.set_subtitle(&sh::firewall_words(&st));
    page.filling.set(true);
    page.ssh.set_active(st.ssh);
    page.folders.set_active(st.folders);
    page.desktop.set_active(st.remote_desktop);
    page.filling.set(false);
    page.connect.set_visible(st.ssh);
    page.connect
        .set_subtitle(&sh::ssh_words(&user_name(), &host));
    page.folders_group.set_visible(st.folders);
    page.desktop_group.set_visible(st.remote_desktop);
    refresh_keys(page);
    refresh_shares(page);
    refresh_paired(page);
}

fn refresh_keys(page: &Rc<SharingPage>) {
    for (_, r, _) in page.keys.borrow_mut().drain(..) {
        page.keys_group.remove(&r);
    }
    let system = match &page.fake {
        Some(dir) => dir.join("ssh").join("system_keys"),
        None => ss::system_keys_path(),
    };
    let n = sh::keys(&std::fs::read_to_string(system).unwrap_or_default()).len();
    let more = sh::system_keys_words(n);
    page.keys_group.set_description(Some(&if more.is_empty() {
        "The public keys that may log in as you.".to_string()
    } else {
        format!("The public keys that may log in as you. {more}")
    }));
    let text = std::fs::read_to_string(keys_path(page)).unwrap_or_default();
    let mut rows = Vec::new();
    for k in sh::keys(&text) {
        let r = adw::ActionRow::builder()
            .title(k.words())
            .use_markup(false)
            .build();
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Remove")
            .valign(gtk::Align::Center)
            .build();
        remove.add_css_class("flat");
        r.add_suffix(&remove);
        let (p, line) = (page.clone(), k.line.clone());
        remove.connect_clicked(move |_| remove_key(&p, &line));
        page.keys_group.add(&r);
        rows.push((k.line, r, remove));
    }
    page.keys.replace(rows);
}

fn read_shares(page: &SharingPage) -> Vec<Share> {
    match &page.fake {
        Some(dir) => {
            sh::parse_shares(&std::fs::read_to_string(dir.join("usershares")).unwrap_or_default())
        }
        None => ss::shares(),
    }
}

fn refresh_shares(page: &Rc<SharingPage>) {
    for (_, r, _, _) in page.shares.borrow_mut().drain(..) {
        page.folders_group.remove(&r);
    }
    if !page.state.get().folders {
        return;
    }
    let host = hostname(page);
    let home = glib::home_dir().to_string_lossy().into_owned();
    let mut rows = Vec::new();
    for s in read_shares(page) {
        let shown = match s.path.strip_prefix(&home) {
            Some(rest) => format!("~{rest}"),
            None => s.path.clone(),
        };
        let r = adw::ActionRow::builder()
            .title(&s.name)
            .subtitle(format!("{shown} · {}", sh::share_address(&host, &s.name)))
            .use_markup(false)
            .subtitle_selectable(true)
            .build();
        let access = gtk::DropDown::from_strings(&["Read only", "Can change"]);
        access.set_selected(u32::from(s.can_change));
        access.set_valign(gtk::Align::Center);
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Stop sharing")
            .valign(gtk::Align::Center)
            .build();
        remove.add_css_class("flat");
        r.add_suffix(&access);
        r.add_suffix(&remove);
        let (p, share) = (page.clone(), s.clone());
        access.connect_selected_notify(move |d| {
            if d.selected() == u32::from(share.can_change) {
                return;
            }
            let (p, share, change) = (p.clone(), share.clone(), d.selected() == 1);
            glib::idle_add_local_once(move || set_access(&p, &share, change));
        });
        let (p, name) = (page.clone(), s.name.clone());
        remove.connect_clicked(move |_| stop_sharing(&p, &name));
        page.folders_group.add(&r);
        rows.push((s, r, access, remove));
    }
    page.shares.replace(rows);
}

fn fake_json(page: &SharingPage, file: &str) -> String {
    page.fake
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join(file)).ok())
        .unwrap_or_default()
}

fn show_paired(page: &Rc<SharingPage>, list: Result<Vec<Paired>, String>) {
    for (_, r, _) in page.paired.borrow_mut().drain(..) {
        page.desktop_group.remove(&r);
    }
    let list = match list {
        Ok(l) => l,
        Err(e) => {
            say(page, &e);
            return;
        }
    };
    let mut rows = Vec::new();
    for d in list {
        let r = adw::ActionRow::builder()
            .title(if d.name.is_empty() {
                "A device"
            } else {
                &d.name
            })
            .use_markup(false)
            .build();
        let forget = button("Forget", "sh-forget");
        forget.add_css_class("flat");
        r.add_suffix(&forget);
        let (p, uuid) = (page.clone(), d.uuid.clone());
        forget.connect_clicked(move |_| forget_device(&p, &uuid));
        page.desktop_group.add(&r);
        rows.push((d, r, forget));
    }
    page.paired.replace(rows);
}

fn refresh_paired(page: &Rc<SharingPage>) {
    if !page.state.get().remote_desktop {
        show_paired(page, Ok(Vec::new()));
        return;
    }
    if page.fake.is_some() {
        let list = sh::parse_paired(&fake_json(page, "sunshine-paired.json"));
        show_paired(page, Ok(list));
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Ok(r) = gio::spawn_blocking(ss::paired).await {
            show_paired(&p, r);
        }
    });
}

/// A switch changed: gimbald (SR3). On failure or cancel the page shows
/// what's in effect again.
fn switched(page: &Rc<SharingPage>, what: &str, on: bool) {
    if page.filling.get() {
        return;
    }
    let st = page.state.get();
    let now = match what {
        "ssh" => st.ssh,
        "folders" => st.folders,
        _ => st.remote_desktop,
    };
    if now == on {
        return;
    }
    let mut f = sharing_file(page);
    match what {
        "ssh" => f.ssh = Some(on),
        "folders" => f.folders = Some(on),
        _ => f.remote_desktop = Some(on),
    }
    let p = page.clone();
    let desktop = what == "remote-desktop";
    apps_page::run_then(
        &page.apps,
        Job::SetSharing(f),
        Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
            let message = apps
                .last_outcome
                .borrow()
                .as_ref()
                .map(|o| o.message.clone())
                .unwrap_or_default();
            if ok {
                say(&p, "");
                apps_page::confirm(apps, &message);
                if desktop {
                    run_sunshine(&p, on);
                }
            } else {
                say(
                    &p,
                    &if message.is_empty() {
                        "Nothing was changed.".to_string()
                    } else {
                        message
                    },
                );
            }
            refresh(&p);
        })),
    );
}

/// After the switch: Sunshine started (and its credentials made once) or
/// stopped, as the person; then the page shows what's running.
fn run_sunshine(page: &Rc<SharingPage>, on: bool) {
    if page.fake.is_some() {
        calls(
            page,
            if on {
                "sunshine start"
            } else {
                "sunshine stop"
            },
        );
        if on {
            calls(page, "sunshine credentials");
        }
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            ss::run_sunshine(on);
            if on {
                ss::sunshine_password().map(|_| ())
            } else {
                Ok(())
            }
        })
        .await;
        if let Ok(Err(e)) = r {
            say(&p, &e);
        }
        refresh(&p);
    });
}

fn new_dialog(page: &Rc<SharingPage>, title: &str, ok_label: &str) -> Rc<Dialog> {
    let entry = gtk::Entry::new();
    let second = gtk::Entry::new();
    second.set_visible(false);
    let error = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    error.add_css_class("error");
    let ok = gtk::Button::builder().label(ok_label).build();
    ok.add_css_class("suggested-action");
    let waiting_label = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(18)
        .margin_end(18)
        .margin_top(12)
        .margin_bottom(18)
        .build();
    content.append(&waiting_label);
    content.append(&entry);
    content.append(&second);
    content.append(&error);
    content.append(&ok);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(460)
        .child(&view)
        .build();
    let d = Rc::new(Dialog {
        dialog,
        entry,
        second,
        error,
        ok,
        waiting: RefCell::default(),
        waiting_label,
        timer: RefCell::default(),
    });
    let (p, dd) = (page.clone(), d.clone());
    d.dialog.connect_closed(move |_| {
        if let Some(t) = dd.timer.borrow_mut().take() {
            t.remove();
        }
        p.dialog.replace(None);
    });
    page.dialog.replace(Some(d.clone()));
    d
}

fn dialog_error(d: &Dialog, text: &str) {
    d.error.set_label(text);
    d.error.set_visible(!text.is_empty());
}

fn close_dialog(page: &SharingPage) {
    let open = page.dialog.borrow().clone();
    if let Some(d) = open {
        d.dialog.close();
    }
}

/// Add a key…: paste one public key line.
pub fn open_key_dialog(page: &Rc<SharingPage>) {
    let d = new_dialog(page, "Add a key", "Add");
    d.entry.set_placeholder_text(Some("ssh-ed25519 AAAA… name"));
    let p = page.clone();
    d.ok.connect_clicked(move |_| {
        let open = p.dialog.borrow().clone();
        if let Some(d) = open {
            add_key(&p, &d.entry.text());
        }
    });
    d.dialog.present(Some(&page.root));
}

/// Adds a key (from the dialog); its error shows in the dialog.
pub fn add_key(page: &Rc<SharingPage>, line: &str) {
    let path = keys_path(page);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let r = fake_fail(page)
        .and_then(|()| sh::add_key(&text, line))
        .and_then(|t| ss::write_keys(&path, &t));
    match r {
        Ok(()) => {
            close_dialog(page);
            say(page, "");
            refresh_keys(page);
        }
        Err(e) => {
            let open = page.dialog.borrow().clone();
            match open {
                Some(d) => dialog_error(&d, &e),
                None => say(page, &e),
            }
        }
    }
}

fn remove_key(page: &Rc<SharingPage>, line: &str) {
    let path = keys_path(page);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    match fake_fail(page).and_then(|()| ss::write_keys(&path, &sh::remove_key(&text, line))) {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh_keys(page);
}

/// Set sharing password…: twice, then gimbald.
pub fn open_password_dialog(page: &Rc<SharingPage>) {
    let d = new_dialog(page, "Sharing password", "Set");
    for e in [&d.entry, &d.second] {
        e.set_visibility(false);
        e.set_input_purpose(gtk::InputPurpose::Password);
        e.set_visible(true);
    }
    d.entry.set_placeholder_text(Some("Sharing password"));
    d.second.set_placeholder_text(Some("Again"));
    let p = page.clone();
    d.ok.connect_clicked(move |_| {
        let open = p.dialog.borrow().clone();
        if let Some(d) = open {
            let (a, b) = (d.entry.text().to_string(), d.second.text().to_string());
            set_password(&p, &a, &b);
        }
    });
    d.dialog.present(Some(&page.root));
}

/// Checks the two entries and sends the password to gimbald.
pub fn set_password(page: &Rc<SharingPage>, a: &str, b: &str) {
    let open = page.dialog.borrow().clone();
    let Some(d) = open else { return };
    if a.is_empty() {
        dialog_error(&d, "Type a password.");
        return;
    }
    if a != b {
        dialog_error(&d, "The two passwords aren't the same.");
        return;
    }
    d.entry.set_text("");
    d.second.set_text("");
    close_dialog(page);
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        Job::SetSharingPassword(Secret(a.to_string())),
        Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
            let message = apps
                .last_outcome
                .borrow()
                .as_ref()
                .map(|o| o.message.clone())
                .unwrap_or_default();
            if ok {
                say(&p, "");
                apps_page::confirm(apps, &message);
            } else {
                say(&p, &message);
            }
        })),
    );
}

/// Share a folder…: a folder dialog.
fn choose_folder(page: &Rc<SharingPage>) {
    let dialog = gtk::FileDialog::builder()
        .title("Share a folder")
        .accept_label("Share")
        .build();
    let window = page
        .root
        .root()
        .and_then(|r| r.downcast::<gtk::Window>().ok());
    let p = page.clone();
    dialog.select_folder(window.as_ref(), gio::Cancellable::NONE, move |res| {
        if let Ok(f) = res
            && let Some(path) = f.path()
        {
            share_folder(&p, &path);
        }
    });
}

fn fake_shares_write(page: &SharingPage, list: &[Share]) {
    let Some(dir) = &page.fake else { return };
    let mut t = String::new();
    for s in list {
        t.push_str(&format!(
            "[{}]\npath={}\ncomment={}\nusershare_acl={},\nguest_ok=n\n\n",
            s.name,
            s.path,
            s.comment,
            sh::acl(s.can_change)
        ));
    }
    let _ = std::fs::write(dir.join("usershares"), t);
}

fn put_share(page: &SharingPage, share: &Share) -> Result<(), String> {
    fake_fail(page)?;
    match &page.fake {
        Some(_) => {
            let mut list = read_shares(page);
            list.retain(|s| s.name != share.name);
            list.push(share.clone());
            fake_shares_write(page, &list);
            calls(
                page,
                &format!("share {} {}", share.name, sh::acl(share.can_change)),
            );
            Ok(())
        }
        None => ss::add_share(&share.name, &share.path, &share.comment, share.can_change),
    }
}

/// Shares a folder, read only.
pub fn share_folder(page: &Rc<SharingPage>, path: &std::path::Path) {
    let taken: Vec<String> = read_shares(page).into_iter().map(|s| s.name).collect();
    let folder = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let share = Share {
        name: sh::share_name(&folder, &taken),
        path: path.to_string_lossy().into_owned(),
        comment: String::new(),
        can_change: false,
        guest: false,
    };
    match put_share(page, &share) {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh_shares(page);
}

fn set_access(page: &Rc<SharingPage>, share: &Share, can_change: bool) {
    let s = Share {
        can_change,
        ..share.clone()
    };
    match put_share(page, &s) {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh_shares(page);
}

/// Stops sharing a folder.
pub fn stop_sharing(page: &Rc<SharingPage>, name: &str) {
    let r = fake_fail(page).and_then(|()| match &page.fake {
        Some(_) => {
            let mut list = read_shares(page);
            list.retain(|s| s.name != name);
            fake_shares_write(page, &list);
            calls(page, &format!("stop sharing {name}"));
            Ok(())
        }
        None => ss::delete_share(name),
    });
    match r {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh_shares(page);
}

fn show_waiting(page: &SharingPage, list: Result<Vec<Waiting>, String>) {
    let open = page.dialog.borrow().clone();
    let Some(d) = open else { return };
    match list {
        Ok(l) => {
            let text = match l.first() {
                None => {
                    "Waiting for a device… Open Moonlight on it and pick this computer.".to_string()
                }
                Some(w) if w.name.is_empty() => "A device is asking to pair.".to_string(),
                Some(w) => format!("{} is asking to pair.", w.name),
            };
            d.waiting_label.set_label(&text);
            if let Some(w) = l.first()
                && d.second.text().is_empty()
                && !w.name.is_empty()
            {
                d.second.set_text(&w.name);
            }
            d.ok.set_sensitive(!l.is_empty());
            d.waiting.replace(l);
        }
        Err(e) => d.waiting_label.set_label(&e),
    }
}

/// Reads the waiting devices: the stand-in's file, or Sunshine off the main
/// thread.
pub fn poll_waiting(page: &Rc<SharingPage>) {
    if page.fake.is_some() {
        show_waiting(
            page,
            Ok(sh::parse_waiting(&fake_json(page, "sunshine-waiting.json"))),
        );
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Ok(r) = gio::spawn_blocking(ss::waiting).await {
            show_waiting(&p, r);
        }
    });
}

/// Pair a device…: the waiting device, its PIN and a name.
pub fn open_pair_dialog(page: &Rc<SharingPage>) {
    let d = new_dialog(page, "Pair a device", "Pair");
    d.waiting_label.set_visible(true);
    d.entry
        .set_placeholder_text(Some("The PIN Moonlight shows"));
    d.entry.set_input_purpose(gtk::InputPurpose::Digits);
    d.entry.set_max_length(4);
    d.second.set_visible(true);
    d.second.set_placeholder_text(Some("A name for the device"));
    d.ok.set_sensitive(false);
    let p = page.clone();
    d.ok.connect_clicked(move |_| {
        let open = p.dialog.borrow().clone();
        if let Some(d) = open {
            pair_device(&p, &d.entry.text(), &d.second.text());
        }
    });
    poll_waiting(page);
    let p = page.clone();
    let id = glib::timeout_add_seconds_local(2, move || {
        poll_waiting(&p);
        glib::ControlFlow::Continue
    });
    d.timer.replace(Some(id));
    d.dialog.present(Some(&page.root));
}

fn paired_done(page: &Rc<SharingPage>, r: Result<(), String>) {
    match r {
        Ok(()) => {
            close_dialog(page);
            say(page, "");
            refresh_paired(page);
        }
        Err(e) => {
            let open = page.dialog.borrow().clone();
            match open {
                Some(d) => dialog_error(&d, &e),
                None => say(page, &e),
            }
        }
    }
}

/// Pairs the waiting device with its PIN.
pub fn pair_device(page: &Rc<SharingPage>, pin: &str, name: &str) {
    let open = page.dialog.borrow().clone();
    let Some(d) = open else { return };
    let Some(w) = d.waiting.borrow().first().cloned() else {
        dialog_error(&d, "No device is asking to pair yet.");
        return;
    };
    let pin = match sh::check_pin(pin) {
        Ok(p) => p,
        Err(e) => {
            dialog_error(&d, &e);
            return;
        }
    };
    let name = sh::device_name(name);
    if let Some(dir) = page.fake.clone() {
        let r = fake_fail(page).and_then(|()| {
            let want = std::fs::read_to_string(dir.join("sunshine-pin")).unwrap_or_default();
            if want.trim() != pin {
                return sh::api_result("{\"status\":false}");
            }
            let mut paired: serde_json::Value =
                serde_json::from_str(&fake_json(page, "sunshine-paired.json"))
                    .unwrap_or(serde_json::json!({"named_certs": [], "status": true}));
            if let Some(a) = paired["named_certs"].as_array_mut() {
                a.push(serde_json::json!({"name": name, "uuid": format!("uuid-{}", w.id)}));
            }
            let _ = std::fs::write(dir.join("sunshine-paired.json"), paired.to_string());
            let _ = std::fs::write(dir.join("sunshine-waiting.json"), "{\"pairings\":[]}");
            calls(page, &format!("pair {} {name}", w.id));
            Ok(())
        });
        paired_done(page, r);
        return;
    }
    let p = page.clone();
    let id = w.id.clone();
    glib::spawn_future_local(async move {
        if let Ok(r) = gio::spawn_blocking(move || ss::pair(&id, &pin, &name)).await {
            paired_done(&p, r);
        }
    });
}

/// Forgets a paired device.
pub fn forget_device(page: &Rc<SharingPage>, uuid: &str) {
    if let Some(dir) = page.fake.clone() {
        let r = fake_fail(page).map(|()| {
            let mut paired: serde_json::Value =
                serde_json::from_str(&fake_json(page, "sunshine-paired.json"))
                    .unwrap_or(serde_json::json!({"named_certs": []}));
            if let Some(a) = paired["named_certs"].as_array_mut() {
                a.retain(|d| d["uuid"] != uuid);
            }
            let _ = std::fs::write(dir.join("sunshine-paired.json"), paired.to_string());
            calls(page, &format!("forget {uuid}"));
        });
        if let Err(e) = r {
            say(page, &e);
        }
        refresh_paired(page);
        return;
    }
    let p = page.clone();
    let uuid = uuid.to_string();
    glib::spawn_future_local(async move {
        if let Ok(r) = gio::spawn_blocking(move || ss::unpair(&uuid)).await {
            match r {
                Ok(()) => say(&p, ""),
                Err(e) => say(&p, &e),
            }
            refresh_paired(&p);
        }
    });
}

/// Sunshine's own settings in the browser (it asks for the user name and
/// password: they're in the keyring as "Sunshine (Gimbal Manager)").
fn open_web(page: &Rc<SharingPage>) {
    if page.fake.is_some() {
        calls(page, "open https://localhost:47990");
        return;
    }
    let window = page
        .root
        .root()
        .and_then(|r| r.downcast::<gtk::Window>().ok());
    gtk::UriLauncher::new("https://localhost:47990").launch(
        window.as_ref(),
        gio::Cancellable::NONE,
        |_| {},
    );
}
