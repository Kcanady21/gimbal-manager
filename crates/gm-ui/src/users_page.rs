// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Users (gimbal-manager-prompts/M11-users.md).
//! - **You:** picture (AccountsService, as you), name, password (`passwd`
//!   through a pseudo-terminal: the keyring follows), fingerprints
//!   (fprintd), log in automatically.
//! - **Other people:** add, administrator or standard, reset a password,
//!   remove (keeping or deleting their files).
//!
//! Your name, other people and automatic login go to gimbald (`SetUsers`:
//! an administrator's password, `users.json`, a rebuild, History; UA2, UA6,
//! Kyle: system changes require an administrator's password). Passwords
//! travel only inside a pipe to gimbald or to `passwd`, and leave the
//! dialog's fields as soon as they're sent.
//!
//! The stand-in (`apps_page::Source::Fake`) uses its folder:
//! `accounts.json` (the accounts), `users.json`, `fprint.json` (a reader
//! and its fingers), `passwd-current` (your current password); it records
//! what the page did in `users-calls`, `passwd-calls` and `face`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::users::{self as us, Account, Person, Secret, UsersFile};

use crate::apps_page::{self, AppsPage, Job, Source};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FakeReader {
    pub fingers: Vec<String>,
}

pub struct UsersPage {
    pub root: gtk::Widget,
    pub apps: Rc<AppsPage>,
    fake: Option<PathBuf>,
    users_path: PathBuf,
    pub me: String,
    pub accounts: RefCell<Vec<Account>>,
    pub status: gtk::Label,
    top: adw::PreferencesGroup,
    pub avatar: adw::Avatar,
    pub picture: gtk::Button,
    pub name: adw::EntryRow,
    pub password: adw::ActionRow,
    pub autologin: adw::SwitchRow,
    pub fp_group: adw::PreferencesGroup,
    pub fp_rows: RefCell<Vec<adw::ActionRow>>,
    pub fp_add: adw::ButtonRow,
    pub fp_remove: adw::ButtonRow,
    fp_device: RefCell<Option<String>>,
    pub fingers: RefCell<Vec<String>>,
    pub others: adw::PreferencesGroup,
    pub other_rows: RefCell<Vec<(Account, adw::ActionRow)>>,
    pub add: adw::ButtonRow,
    pub pw_dialog: RefCell<Option<Rc<PasswordDialog>>>,
    pub add_dialog: RefCell<Option<Rc<AddDialog>>>,
    pub person: RefCell<Option<Rc<PersonDialog>>>,
    pub enroll: RefCell<Option<Rc<EnrollDialog>>>,
    filling: Cell<bool>,
}

pub struct PasswordDialog {
    pub dialog: adw::Dialog,
    pub current: adw::PasswordEntryRow,
    pub new: adw::PasswordEntryRow,
    pub again: adw::PasswordEntryRow,
    pub strength: gtk::Label,
    pub change: gtk::Button,
    pub message: gtk::Label,
}

pub struct AddDialog {
    pub dialog: adw::Dialog,
    pub name: adw::EntryRow,
    pub username: adw::EntryRow,
    pub admin: adw::SwitchRow,
    pub password: adw::PasswordEntryRow,
    pub again: adw::PasswordEntryRow,
    pub strength: gtk::Label,
    pub add: gtk::Button,
    pub message: gtk::Label,
    username_edited: Cell<bool>,
}

pub struct PersonDialog {
    pub dialog: adw::Dialog,
    pub who: Account,
    pub admin: adw::SwitchRow,
    pub reset: adw::ButtonRow,
    pub new_password: adw::PasswordEntryRow,
    pub keep_files: adw::SwitchRow,
    pub remove: adw::ButtonRow,
    pub message: gtk::Label,
}

pub struct EnrollDialog {
    pub dialog: adw::Dialog,
    pub finger: String,
    pub words: gtk::Label,
    pub bar: gtk::LevelBar,
    pub stages: Cell<u32>,
}

fn message_label(name: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["error"])
        .visible(false)
        .build();
    l.set_widget_name(name);
    l
}

fn tell(l: &gtk::Label, text: &str) {
    l.set_label(text);
    l.set_visible(!text.is_empty());
}

fn dialog(title: &str, content: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    adw::Dialog::builder()
        .title(title)
        .content_width(460)
        .child(&view)
        .build()
}

fn pill(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::End)
        .css_classes(["suggested-action", "pill"])
        .build();
    b.set_widget_name(name);
    b
}

pub fn build(apps: Rc<AppsPage>) -> Rc<UsersPage> {
    let (fake, users_path) = match &apps.source {
        Source::System => (None, PathBuf::from("/etc/nixos").join(us::FILE_NAME)),
        Source::Fake(dir) => (Some(dir.clone()), dir.join(us::FILE_NAME)),
    };
    let me = match &fake {
        Some(dir) => std::fs::read_to_string(dir.join("me"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "kyle".into()),
        None => gm_system::users::me(),
    };
    let prefs = adw::PreferencesPage::new();
    let status = message_label("us-status");
    status.set_visible(true);
    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);

    // You (UA1).
    let you = adw::PreferencesGroup::builder().title("You").build();
    let avatar = adw::Avatar::builder().size(64).show_initials(true).build();
    let picture = gtk::Button::builder()
        .label("Change picture…")
        .valign(gtk::Align::Center)
        .build();
    picture.set_widget_name("us-picture");
    let pic_row = adw::ActionRow::new();
    pic_row.add_prefix(&avatar);
    pic_row.add_suffix(&picture);
    let name = adw::EntryRow::builder()
        .title("Your name")
        .show_apply_button(true)
        .build();
    name.set_widget_name("us-name");
    let password = adw::ActionRow::builder()
        .title("Password")
        .subtitle("Your keyring's password changes with it")
        .activatable(true)
        .build();
    password.set_widget_name("us-password");
    password.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let autologin = adw::SwitchRow::builder()
        .title("Log in automatically")
        .subtitle("Anyone who turns the computer on gets your desktop. With disk encryption, the disk password still comes first. Your keyring asks for your password once after you log in.")
        .build();
    autologin.set_widget_name("us-autologin");
    you.add(&pic_row);
    you.add(&name);
    you.add(&password);
    you.add(&autologin);

    // Fingerprints.
    let fp_group = adw::PreferencesGroup::builder()
        .title("Fingerprints")
        .description("Unlock the screen and answer password questions with a finger. Logging in still takes your password.")
        .visible(false)
        .build();
    let fp_add = adw::ButtonRow::builder()
        .title("Add a finger…")
        .start_icon_name("list-add-symbolic")
        .build();
    fp_add.set_widget_name("us-fp-add");
    let fp_remove = adw::ButtonRow::builder()
        .title("Remove all fingers")
        .build();
    fp_remove.add_css_class("destructive-action");
    fp_remove.set_widget_name("us-fp-remove");
    fp_group.add(&fp_add);
    fp_group.add(&fp_remove);

    // Other people.
    let others = adw::PreferencesGroup::builder()
        .title("Other people")
        .description("Adding, changing or removing someone asks for an administrator's password.")
        .build();
    let add = adw::ButtonRow::builder()
        .title("Add someone…")
        .start_icon_name("list-add-symbolic")
        .build();
    add.set_widget_name("us-add");
    others.add(&add);

    prefs.add(&top);
    prefs.add(&you);
    prefs.add(&fp_group);
    prefs.add(&others);

    let page = Rc::new(UsersPage {
        root: prefs.upcast(),
        apps,
        fake,
        users_path,
        me,
        accounts: RefCell::default(),
        status,
        top,
        avatar,
        picture,
        name,
        password,
        autologin,
        fp_group,
        fp_rows: RefCell::default(),
        fp_add,
        fp_remove,
        fp_device: RefCell::default(),
        fingers: RefCell::default(),
        others,
        other_rows: RefCell::default(),
        add,
        pw_dialog: RefCell::default(),
        add_dialog: RefCell::default(),
        person: RefCell::default(),
        enroll: RefCell::default(),
        filling: Cell::new(false),
    });
    connect(&page);
    page
}

fn connect(page: &Rc<UsersPage>) {
    let p = page.clone();
    page.name
        .connect_apply(move |e| set_name(&p, e.text().trim()));
    let p = page.clone();
    page.password.connect_activated(move |_| show_password(&p));
    let p = page.clone();
    page.autologin.connect_active_notify(move |s| {
        if !p.filling.get() {
            set_autologin(&p, s.is_active());
        }
    });
    let p = page.clone();
    page.add.connect_activated(move |_| show_add(&p));
    let p = page.clone();
    page.fp_add.connect_activated(move |_| add_finger(&p));
    let p = page.clone();
    page.fp_remove
        .connect_activated(move |_| remove_fingers(&p));
    let p = page.clone();
    page.picture.connect_clicked(move |b| {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Pictures"));
        filter.add_mime_type("image/*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Choose your picture")
            .filters(&filters)
            .build();
        let parent = b.root().and_downcast::<gtk::Window>();
        let p = p.clone();
        glib::spawn_future_local(async move {
            if let Ok(file) = chooser.open_future(parent.as_ref()).await
                && let Some(path) = file.path()
            {
                set_picture(&p, &path);
            }
        });
    });
    let p = page.clone();
    page.root.connect_map(move |_| refresh(&p));
}

fn say(page: &UsersPage, text: &str) {
    page.status.set_label(text);
    page.top.set_visible(!text.is_empty());
}

fn file(page: &UsersPage) -> UsersFile {
    std::fs::read_to_string(&page.users_path)
        .ok()
        .and_then(|t| UsersFile::parse(&t).ok())
        .unwrap_or(UsersFile {
            version: 1,
            ..UsersFile::default()
        })
}

/// Reads the accounts and the reader again.
pub fn refresh(page: &Rc<UsersPage>) {
    let accounts = match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("accounts.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
        None => gm_system::users::accounts(),
    };
    page.accounts.replace(accounts);
    fill(page);
    refresh_fingers(page);
}

fn face_path(page: &UsersPage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("face"),
        None => glib::home_dir().join(".face"),
    }
}

fn fill(page: &Rc<UsersPage>) {
    page.filling.set(true);
    let accounts = page.accounts.borrow().clone();
    let me = accounts
        .iter()
        .find(|a| a.username == page.me)
        .cloned()
        .unwrap_or(Account {
            username: page.me.clone(),
            name: page.me.clone(),
            ..Account::default()
        });
    page.avatar.set_text(Some(&me.name));
    let face = face_path(page);
    match gtk::gdk::Texture::from_filename(&face) {
        Ok(t) if face.exists() => page.avatar.set_custom_image(Some(&t)),
        _ => page.avatar.set_custom_image(None::<&gtk::gdk::Paintable>),
    }
    // The page's own refresh isn't an edit: without this the entry shows its
    // apply button again after a change went through.
    if page.name.text() != me.name {
        page.name.set_show_apply_button(false);
        page.name.set_text(&me.name);
        page.name.set_show_apply_button(true);
    }
    page.autologin
        .set_active(file(page).autologin.as_deref() == Some(page.me.as_str()));
    for (_, r) in page.other_rows.take() {
        page.others.remove(&r);
    }
    let mut rows = Vec::new();
    for a in accounts.iter().filter(|a| a.username != page.me) {
        let row = adw::ActionRow::builder()
            .title(a.name.as_str())
            .subtitle(person_words(a))
            .use_markup(false)
            .activatable(true)
            .build();
        row.set_widget_name(&format!("us-person-{}", a.username));
        row.add_prefix(
            &adw::Avatar::builder()
                .size(32)
                .show_initials(true)
                .text(a.name.as_str())
                .build(),
        );
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (p, who) = (page.clone(), a.clone());
        row.connect_activated(move |_| show_person(&p, &who));
        page.others.remove(&page.add);
        page.others.add(&row);
        page.others.add(&page.add);
        rows.push((a.clone(), row));
    }
    page.other_rows.replace(rows);
    page.filling.set(false);
}

fn person_words(a: &Account) -> String {
    let mut s = if a.admin { "Administrator" } else { "Standard" }.to_string();
    s.push_str(&format!(" · {}", a.username));
    if a.logged_in {
        s.push_str(" · logged in now");
    }
    s
}

/// A change for gimbald (an administrator's password, maybe a rebuild).
fn send(
    page: &Rc<UsersPage>,
    new: UsersFile,
    passwords: Secret,
    delete_homes: Vec<String>,
    then: impl Fn(bool) + 'static,
) {
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        Job::SetUsers {
            file: new,
            passwords,
            delete_homes,
            // gimbald can still mark a password to change at the next login
            // (`chage -d 0`), but Noctalia's greeter can't take a new one.
            expire: vec![],
        },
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
                say(
                    &p,
                    if message.is_empty() {
                        "Nothing was changed."
                    } else {
                        &message
                    },
                );
            }
            then(ok);
            refresh(&p);
        })),
    );
}

pub fn set_name(page: &Rc<UsersPage>, name: &str) {
    if !us::name_ok(name) {
        say(page, "Your name can't be empty or use : \" \\ $ or `.");
        return;
    }
    let mut f = file(page);
    f.version = 1;
    // users.json's own name is the main account's; anyone added here has
    // theirs in their entry (seen in the build VM: a second person's change
    // went to the main account).
    if page.me == main_user(page) {
        f.name = Some(name.to_string());
    } else {
        match f.people.iter_mut().find(|p| p.username == page.me) {
            Some(p) => p.name = name.to_string(),
            None => {
                say(
                    page,
                    "This account wasn't added in Gimbal Manager, so its name isn't changed here.",
                );
                return;
            }
        }
    }
    send(page, f, Secret::default(), vec![], |_| {});
}

pub fn set_autologin(page: &Rc<UsersPage>, on: bool) {
    let mut f = file(page);
    f.version = 1;
    f.autologin = on.then(|| page.me.clone());
    send(page, f, Secret::default(), vec![], |_| {});
}

fn set_picture(page: &Rc<UsersPage>, path: &Path) {
    if let Some(dir) = &page.fake {
        let _ = std::fs::copy(path, dir.join("face"));
        refresh(page);
        return;
    }
    let (p, path) = (page.clone(), path.to_path_buf());
    glib::spawn_future_local(async move {
        if let Err(e) = gm_system::users::set_picture(&path).await {
            say(&p, &e);
        }
        refresh(&p);
    });
}

// Your password.

fn strength_label(name: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    l.set_widget_name(name);
    l
}

fn show_password(page: &Rc<UsersPage>) {
    let prefs = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::new();
    let current = adw::PasswordEntryRow::builder()
        .title("Current password")
        .build();
    current.set_widget_name("us-pw-current");
    let new = adw::PasswordEntryRow::builder()
        .title("New password")
        .build();
    new.set_widget_name("us-pw-new");
    let again = adw::PasswordEntryRow::builder()
        .title("New password again")
        .build();
    again.set_widget_name("us-pw-again");
    g.add(&current);
    g.add(&new);
    g.add(&again);
    let strength = strength_label("us-pw-strength");
    let message = message_label("us-pw-message");
    let change = pill("Change password", "us-pw-change");
    let foot = gtk::Box::new(gtk::Orientation::Vertical, 6);
    foot.append(&strength);
    foot.append(&message);
    foot.append(&change);
    g.add(&foot);
    prefs.add(&g);
    let d = dialog("Change password", &prefs);
    let pd = Rc::new(PasswordDialog {
        dialog: d.clone(),
        current,
        new,
        again,
        strength,
        change,
        message,
    });
    let (me, x) = (page.me.clone(), pd.clone());
    pd.new.connect_changed(move |e| {
        let t = e.text();
        x.strength.set_label(if t.is_empty() {
            ""
        } else {
            us::strength(&t, &me).1
        });
    });
    let (p, x) = (page.clone(), pd.clone());
    pd.change.connect_clicked(move |_| change_password(&p, &x));
    let p = page.clone();
    d.connect_closed(move |_| {
        p.pw_dialog.replace(None);
    });
    page.pw_dialog.replace(Some(pd));
    d.present(Some(&page.root));
}

pub fn change_password(page: &Rc<UsersPage>, d: &Rc<PasswordDialog>) {
    let (current, new, again) = (
        d.current.text().to_string(),
        d.new.text().to_string(),
        d.again.text().to_string(),
    );
    if new != again {
        tell(&d.message, "The new passwords don't match.");
        return;
    }
    let (good, words) = us::strength(&new, &page.me);
    if !good {
        tell(&d.message, words);
        return;
    }
    if current.is_empty() {
        tell(&d.message, "Type your current password.");
        return;
    }
    // Out of the fields as soon as they're read.
    d.current.set_text("");
    d.new.set_text("");
    d.again.set_text("");
    tell(&d.message, "");
    d.change.set_sensitive(false);
    if let Some(dir) = &page.fake {
        let now = std::fs::read_to_string(dir.join("passwd-current")).unwrap_or_default();
        let r = if now.trim() == current {
            let _ = std::fs::write(dir.join("passwd-current"), &new);
            Ok(())
        } else {
            Err("The current password isn't right.".to_string())
        };
        password_done(page, d, r);
        return;
    }
    let (p, d) = (page.clone(), d.clone());
    glib::spawn_future_local(async move {
        let r = gm_system::users::change_password(&current, &new).await;
        password_done(&p, &d, r);
    });
}

fn password_done(page: &Rc<UsersPage>, d: &Rc<PasswordDialog>, r: Result<(), String>) {
    d.change.set_sensitive(true);
    match r {
        Ok(()) => {
            d.dialog.close();
            say(page, "");
            apps_page::confirm(
                &page.apps,
                "Your password was changed. Your keyring uses it too.",
            );
        }
        Err(e) => tell(&d.message, &e),
    }
}

// Other people.

fn show_add(page: &Rc<UsersPage>) {
    let prefs = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder().title("Name").build();
    name.set_widget_name("us-add-name");
    let username = adw::EntryRow::builder().title("Username").build();
    username.set_widget_name("us-add-username");
    let admin = adw::SwitchRow::builder()
        .title("Administrator")
        .subtitle("Can change the system and add people")
        .build();
    admin.set_widget_name("us-add-admin");
    g.add(&name);
    g.add(&username);
    g.add(&admin);
    prefs.add(&g);
    // No "they choose it at their first login": Noctalia's greeter can't
    // ask for a new password, so an expired one locks them out (build VM).
    let pg = adw::PreferencesGroup::builder()
        .title("Password")
        .description("Tell them their password. They can change it in Settings → Users.")
        .build();
    let password = adw::PasswordEntryRow::builder().title("Password").build();
    password.set_widget_name("us-add-password");
    let again = adw::PasswordEntryRow::builder()
        .title("Password again")
        .build();
    again.set_widget_name("us-add-again");
    pg.add(&password);
    pg.add(&again);
    let strength = strength_label("us-add-strength");
    let message = message_label("us-add-message");
    let addb = pill("Add", "us-add-add");
    let foot = gtk::Box::new(gtk::Orientation::Vertical, 6);
    foot.append(&strength);
    foot.append(&message);
    foot.append(&addb);
    pg.add(&foot);
    prefs.add(&pg);
    let d = dialog("Add someone", &prefs);
    let ad = Rc::new(AddDialog {
        dialog: d.clone(),
        name,
        username,
        admin,
        password,
        again,
        strength,
        add: addb,
        message,
        username_edited: Cell::new(false),
    });
    let (p, a) = (page.clone(), ad.clone());
    ad.name.connect_changed(move |e| {
        if !a.username_edited.get() {
            let taken: Vec<String> = p
                .accounts
                .borrow()
                .iter()
                .map(|x| x.username.clone())
                .collect();
            a.username.set_text(&us::username_for(&e.text(), &taken));
            a.username_edited.set(false);
        }
    });
    let a = ad.clone();
    ad.username.connect_changed(move |e| {
        if e.has_focus() {
            a.username_edited.set(true);
        }
    });
    let a = ad.clone();
    ad.password.connect_changed(move |e| {
        let t = e.text();
        let u = a.username.text();
        a.strength.set_label(if t.is_empty() {
            ""
        } else {
            us::strength(&t, &u).1
        });
    });
    let (p, a) = (page.clone(), ad.clone());
    ad.add.connect_clicked(move |_| add_person(&p, &a));
    let p = page.clone();
    d.connect_closed(move |_| {
        p.add_dialog.replace(None);
    });
    page.add_dialog.replace(Some(ad));
    d.present(Some(&page.root));
}

pub fn add_person(page: &Rc<UsersPage>, a: &Rc<AddDialog>) {
    let name = a.name.text().trim().to_string();
    let username = a.username.text().trim().to_string();
    let (pw, again) = (a.password.text().to_string(), a.again.text().to_string());
    if pw != again {
        tell(&a.message, "The passwords don't match.");
        return;
    }
    let (good, words) = us::strength(&pw, &username);
    if !good {
        tell(&a.message, words);
        return;
    }
    if page
        .accounts
        .borrow()
        .iter()
        .any(|x| x.username == username)
    {
        tell(
            &a.message,
            &format!("“{username}” is already someone's username."),
        );
        return;
    }
    let mut f = file(page);
    f.version = 1;
    f.people.push(Person {
        username: username.clone(),
        name,
        admin: a.admin.is_active(),
    });
    if let Err(e) = f.check(&main_user(page)) {
        tell(&a.message, &e);
        return;
    }
    a.password.set_text("");
    a.again.set_text("");
    tell(&a.message, "");
    a.dialog.close();
    send(
        page,
        f,
        Secret(format!("{username}:{pw}\n")),
        vec![],
        |_| {},
    );
}

fn main_user(page: &UsersPage) -> String {
    page.accounts
        .borrow()
        .iter()
        .find(|a| a.main)
        .map(|a| a.username.clone())
        .unwrap_or_else(|| page.me.clone())
}

pub fn show_person(page: &Rc<UsersPage>, who: &Account) {
    let prefs = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::new();
    let admin = adw::SwitchRow::builder()
        .title("Administrator")
        .subtitle("Can change the system and add people")
        .active(who.admin)
        .build();
    admin.set_widget_name("us-person-admin");
    g.add(&admin);
    prefs.add(&g);
    let pg = adw::PreferencesGroup::builder()
        .title("Reset password")
        .build();
    let new_password = adw::PasswordEntryRow::builder()
        .title("New password")
        .build();
    new_password.set_widget_name("us-person-password");
    let reset = adw::ButtonRow::builder().title("Reset password").build();
    reset.set_widget_name("us-person-reset");
    pg.add(&new_password);
    pg.add(&reset);
    prefs.add(&pg);
    let rg = adw::PreferencesGroup::builder().title("Remove").build();
    let keep_files = adw::SwitchRow::builder()
        .title("Keep their files")
        .subtitle(format!(
            "In /home/{}, for an administrator to look through",
            who.username
        ))
        .active(true)
        .build();
    keep_files.set_widget_name("us-person-keep");
    let remove = adw::ButtonRow::builder()
        .title(format!("Remove {}", who.name))
        .build();
    remove.add_css_class("destructive-action");
    remove.set_widget_name("us-person-remove");
    rg.add(&keep_files);
    rg.add(&remove);
    prefs.add(&rg);
    let message = message_label("us-person-message");
    let mg = adw::PreferencesGroup::new();
    mg.add(&message);
    prefs.add(&mg);
    let d = dialog(&who.name, &prefs);
    let pd = Rc::new(PersonDialog {
        dialog: d.clone(),
        who: who.clone(),
        admin,
        reset,
        new_password,
        keep_files,
        remove,
        message,
    });
    // Rules that keep the computer usable (UA3).
    let accounts = page.accounts.borrow().clone();
    if let Some(why) = us::cant_remove(who, &page.me, &accounts) {
        pd.remove.set_sensitive(false);
        pd.keep_files.set_sensitive(false);
        pd.keep_files.set_subtitle(&why);
    }
    if who.main {
        pd.admin.set_sensitive(false);
        pd.admin
            .set_subtitle("The account that set up this computer stays an administrator");
    }
    let (p, x) = (page.clone(), pd.clone());
    pd.admin
        .connect_active_notify(move |s| set_admin(&p, &x, s.is_active()));
    let (p, x) = (page.clone(), pd.clone());
    pd.reset.connect_activated(move |_| reset_password(&p, &x));
    let (p, x) = (page.clone(), pd.clone());
    pd.remove.connect_activated(move |_| ask_remove(&p, &x));
    let p = page.clone();
    d.connect_closed(move |_| {
        p.person.replace(None);
    });
    page.person.replace(Some(pd));
    d.present(Some(&page.root));
}

fn set_admin(page: &Rc<UsersPage>, d: &Rc<PersonDialog>, on: bool) {
    let mut f = file(page);
    f.version = 1;
    match f.people.iter_mut().find(|p| p.username == d.who.username) {
        Some(p) => p.admin = on,
        None => {
            tell(
                &d.message,
                "This account wasn't added here, so Gimbal doesn't change it.",
            );
            return;
        }
    }
    send(page, f, Secret::default(), vec![], |_| {});
}

pub fn reset_password(page: &Rc<UsersPage>, d: &Rc<PersonDialog>) {
    let pw = d.new_password.text().to_string();
    let (good, words) = us::strength(&pw, &d.who.username);
    if !good {
        tell(&d.message, words);
        return;
    }
    d.new_password.set_text("");
    tell(&d.message, "");
    let mut f = file(page);
    f.version = 1;
    let x = d.clone();
    send(
        page,
        f,
        Secret(format!("{}:{pw}\n", d.who.username)),
        vec![],
        move |ok| {
            if ok {
                // The page's own note is under this dialog (seen in the build VM).
                tell(
                    &x.message,
                    &format!(
                        "{}'s password was reset. Tell them the new one.",
                        x.who.name
                    ),
                );
            }
        },
    );
}

fn ask_remove(page: &Rc<UsersPage>, d: &Rc<PersonDialog>) {
    let keep = d.keep_files.is_active();
    let a = adw::AlertDialog::builder()
        .heading(format!("Remove {}?", d.who.name))
        .body(if keep {
            format!("They can't log in any more. Their files stay in /home/{}.", d.who.username)
        } else {
            format!("They can't log in any more, and their files in /home/{} are deleted. This can't be undone.", d.who.username)
        })
        .build();
    a.add_response("cancel", "Cancel");
    a.add_response("remove", "Remove");
    a.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let (p, x) = (page.clone(), d.clone());
    a.connect_response(None, move |_, r| {
        if r == "remove" {
            remove_person(&p, &x);
        }
    });
    a.present(Some(&d.dialog));
}

pub fn remove_person(page: &Rc<UsersPage>, d: &Rc<PersonDialog>) {
    let mut f = file(page);
    f.version = 1;
    let before = f.people.len();
    f.people.retain(|p| p.username != d.who.username);
    if f.people.len() == before {
        tell(
            &d.message,
            "This account wasn't added here, so Gimbal doesn't remove it.",
        );
        return;
    }
    if f.autologin.as_deref() == Some(d.who.username.as_str()) {
        f.autologin = None;
    }
    let delete = if d.keep_files.is_active() {
        vec![]
    } else {
        vec![d.who.username.clone()]
    };
    d.dialog.close();
    send(page, f, Secret::default(), delete, |_| {});
}

// Fingerprints.

fn refresh_fingers(page: &Rc<UsersPage>) {
    if let Some(dir) = &page.fake {
        let r: Option<FakeReader> = std::fs::read_to_string(dir.join("fprint.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        page.fp_device
            .replace(r.as_ref().map(|_| "/fake/reader".to_string()));
        page.fingers
            .replace(r.map(|r| r.fingers).unwrap_or_default());
        fill_fingers(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let dev = gm_system::users::fprint::device().await;
        let fingers = match &dev {
            Some(d) => gm_system::users::fprint::list(d).await,
            None => Vec::new(),
        };
        if let Some(p) = weak.upgrade() {
            p.fp_device.replace(dev);
            p.fingers.replace(fingers);
            fill_fingers(&p);
        }
    });
}

fn fill_fingers(page: &Rc<UsersPage>) {
    page.fp_group.set_visible(page.fp_device.borrow().is_some());
    for r in page.fp_rows.take() {
        page.fp_group.remove(&r);
    }
    let mut rows = Vec::new();
    for f in page.fingers.borrow().iter() {
        let r = adw::ActionRow::builder().title(us::finger_words(f)).build();
        r.add_prefix(&gtk::Image::from_icon_name("auth-fingerprint-symbolic"));
        page.fp_group.remove(&page.fp_add);
        page.fp_group.remove(&page.fp_remove);
        page.fp_group.add(&r);
        page.fp_group.add(&page.fp_add);
        page.fp_group.add(&page.fp_remove);
        rows.push(r);
    }
    page.fp_remove.set_visible(!rows.is_empty());
    page.fp_rows.replace(rows);
}

fn add_finger(page: &Rc<UsersPage>) {
    let Some(dev) = page.fp_device.borrow().clone() else {
        return;
    };
    let have = page.fingers.borrow().clone();
    let Some(finger) = us::FINGERS.iter().find(|f| !have.iter().any(|h| h == *f)) else {
        say(page, "All ten fingers are added.");
        return;
    };
    let words = gtk::Label::builder()
        .label("Touch the sensor with your finger.")
        .wrap(true)
        .build();
    words.set_widget_name("us-fp-words");
    words.add_css_class("title-4");
    let bar = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(1.0)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    content.append(
        &gtk::Image::builder()
            .icon_name("auth-fingerprint-symbolic")
            .pixel_size(96)
            .build(),
    );
    content.append(&words);
    content.append(&bar);
    let d = dialog(
        &format!("Add {}", us::finger_words(finger).to_lowercase()),
        &content,
    );
    let ed = Rc::new(EnrollDialog {
        dialog: d.clone(),
        finger: finger.to_string(),
        words,
        bar,
        stages: Cell::new(0),
    });
    page.enroll.replace(Some(ed.clone()));
    let p = page.clone();
    d.connect_closed(move |_| {
        p.enroll.replace(None);
    });
    d.present(Some(&page.root));
    if page.fake.is_some() {
        return; // the tests drive `enroll_step`
    }
    let (p, e) = (page.clone(), ed.clone());
    let finger = finger.to_string();
    glib::spawn_future_local(async move {
        let e2 = e.clone();
        let r = gm_system::users::fprint::enroll(&dev, &finger, move |s| enroll_step_words(&e2, s))
            .await;
        if r.is_ok() {
            glib::timeout_future(std::time::Duration::from_millis(900)).await;
            e.dialog.close();
        }
        refresh_fingers(&p);
    });
}

/// One of fprintd's results on the enroll dialog.
fn enroll_step_words(e: &EnrollDialog, result: &str) {
    let (words, done, ok) = us::enroll_words(result);
    e.words.set_label(words);
    if result == "enroll-stage-passed" {
        e.stages.set(e.stages.get() + 1);
        // Readers ask 5 to 15 touches; the bar shows progress, not a count.
        e.bar.set_value((e.stages.get() as f64 / 8.0).min(0.95));
    }
    if done {
        e.bar.set_value(if ok { 1.0 } else { 0.0 });
    }
}

/// The stand-in's reader, for the tests: one result as fprintd sends it.
#[cfg_attr(not(test), allow(dead_code))]
pub fn enroll_step(page: &Rc<UsersPage>, result: &str) {
    let Some(e) = page.enroll.borrow().clone() else {
        return;
    };
    enroll_step_words(&e, result);
    if result == "enroll-completed"
        && let Some(dir) = &page.fake
    {
        let path = dir.join("fprint.json");
        let mut r: FakeReader = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        r.fingers.push(e.finger.clone());
        let _ = std::fs::write(&path, serde_json::to_string(&r).unwrap_or_default());
        refresh_fingers(page);
    }
}

fn remove_fingers(page: &Rc<UsersPage>) {
    if let Some(dir) = &page.fake {
        let _ = std::fs::write(
            dir.join("fprint.json"),
            serde_json::to_string(&FakeReader::default()).unwrap_or_default(),
        );
        refresh_fingers(page);
        return;
    }
    let Some(dev) = page.fp_device.borrow().clone() else {
        return;
    };
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = gm_system::users::fprint::delete_all(&dev).await {
            say(&p, &format!("Couldn't remove the fingers ({e})."));
        }
        refresh_fingers(&p);
    });
}
