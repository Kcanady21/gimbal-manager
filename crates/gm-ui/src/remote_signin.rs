// SPDX-License-Identifier: GPL-3.0-or-later
//! The remote desktop sign-in (gimbal-manager-prompts/M34-sunshine-own-sign-in.md):
//! the dialog that creates, changes or asks for it, and Sunshine reached
//! through gm-system or the stand-in. Used by Settings → Sharing and the
//! welcome.
//!
//! The sign-in is always the person's own: Gimbal Manager never makes one,
//! never rewrites one to get in, and keeps the password only in memory, or
//! in the login keyring when the person ticks "Remember in my keyring".
//!
//! The stand-in (`apps_page::Source::Fake`) keeps Sunshine's sign-in in
//! `sunshine_state.json` (the user name and a SHA-256 of the password),
//! the keyring in `keyring.json` (`keyring-refuses` makes it refuse), the
//! sign-in made before 0.42.0 as `old-keyring`, and records calls (never a
//! password) in the caller's calls file.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::sharing::{self as sh, Paired, SunError, Waiting};
use gm_system::sharing::{self as ss, SignIn};

use crate::apps_page;

/// What the dialog is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A new sign-in (SI1). `replace`: the old one is taken out first
    /// ("Forgot it?", or the one Gimbal Manager made, SI6).
    Create { replace: bool },
    /// The current password, then a new sign-in (SI4).
    Change { user: String },
    /// The password, to reach Sunshine (SI5).
    Ask { user: String },
}

pub struct SignInDialog {
    pub dialog: adw::Dialog,
    pub kind: RefCell<Kind>,
    pub intro: gtk::Label,
    pub warning: gtk::Label,
    pub current: adw::PasswordEntryRow,
    pub user: adw::EntryRow,
    pub password: adw::PasswordEntryRow,
    pub again: adw::PasswordEntryRow,
    pub remember: gtk::CheckButton,
    pub forgot: gtk::Button,
    pub error: gtk::Label,
    pub ok: gtk::Button,
    /// The OK path finished: closing isn't a cancel.
    pub done: Cell<bool>,
    pub busy: Cell<bool>,
}

/// What the person typed: the new (or asked-for) sign-in, the current
/// password for a change, and whether to remember it.
pub struct Choice {
    pub sign_in: SignIn,
    pub current: Option<String>,
    pub remember: bool,
}

fn wrapped(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .build()
}

pub fn new_dialog(kind: Kind) -> Rc<SignInDialog> {
    let intro = wrapped(sh::SIGN_IN_NOT_LOGIN);
    intro.set_widget_name("rd-intro");
    let warning = wrapped(sh::SIGN_IN_WARNING);
    warning.add_css_class("dim-label");
    warning.set_widget_name("rd-warning");
    let current = adw::PasswordEntryRow::builder()
        .title(sh::CURRENT_LABEL)
        .build();
    current.set_widget_name("rd-current");
    let user = adw::EntryRow::builder().title(sh::USER_LABEL).build();
    user.set_widget_name("rd-user");
    let password = adw::PasswordEntryRow::builder()
        .title(sh::PASSWORD_LABEL)
        .build();
    password.set_widget_name("rd-password");
    let again = adw::PasswordEntryRow::builder()
        .title(sh::AGAIN_LABEL)
        .build();
    again.set_widget_name("rd-again");
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    for r in [
        current.upcast_ref::<gtk::Widget>(),
        user.upcast_ref(),
        password.upcast_ref(),
        again.upcast_ref(),
    ] {
        list.append(r);
    }
    let remember = gtk::CheckButton::with_label(sh::REMEMBER_LABEL);
    remember.set_active(false);
    remember.set_widget_name("rd-remember");
    let forgot = gtk::Button::with_label("Forgot it?");
    forgot.add_css_class("flat");
    forgot.set_halign(gtk::Align::Start);
    forgot.set_widget_name("rd-forgot");
    let error = wrapped("");
    error.add_css_class("error");
    error.set_visible(false);
    error.set_widget_name("rd-error");
    let ok = gtk::Button::builder().label("Create sign-in").build();
    ok.add_css_class("suggested-action");
    ok.set_widget_name("rd-ok");
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(18)
        .margin_end(18)
        .margin_top(12)
        .margin_bottom(18)
        .build();
    for w in [
        intro.upcast_ref::<gtk::Widget>(),
        warning.upcast_ref(),
        list.upcast_ref(),
        remember.upcast_ref(),
        forgot.upcast_ref(),
        error.upcast_ref(),
        ok.upcast_ref(),
    ] {
        content.append(w);
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .content_width(480)
        .child(&view)
        .build();
    let d = Rc::new(SignInDialog {
        dialog,
        kind: RefCell::new(kind.clone()),
        intro,
        warning,
        current,
        user,
        password,
        again,
        remember,
        forgot,
        error,
        ok,
        done: Cell::new(false),
        busy: Cell::new(false),
    });
    set_kind(&d, kind);
    let dd = d.clone();
    d.forgot.connect_clicked(move |_| {
        set_kind(&dd, Kind::Create { replace: true });
    });
    d
}

/// Shows the dialog's fields and words for `kind`.
pub fn set_kind(d: &SignInDialog, kind: Kind) {
    show_error(d, "");
    match &kind {
        Kind::Create { replace } => {
            d.dialog.set_title(sh::SIGN_IN_TITLE);
            d.intro.set_label(&if *replace {
                format!(
                    "{} The old sign-in is removed; paired devices stay paired.",
                    sh::SIGN_IN_NOT_LOGIN
                )
            } else {
                sh::SIGN_IN_NOT_LOGIN.to_string()
            });
            d.ok.set_label("Create sign-in");
        }
        Kind::Change { .. } => {
            d.dialog.set_title(sh::CHANGE_TITLE);
            d.intro.set_label(sh::SIGN_IN_NOT_LOGIN);
            d.ok.set_label("Change sign-in");
        }
        Kind::Ask { user } => {
            d.dialog.set_title(sh::ASK_TITLE);
            d.intro.set_label(&sh::ask_words(user));
            d.ok.set_label("Continue");
        }
    }
    let ask = matches!(kind, Kind::Ask { .. });
    let change = matches!(kind, Kind::Change { .. });
    d.warning.set_visible(!ask);
    d.current.set_visible(change);
    d.forgot.set_visible(change);
    d.user.set_visible(!ask);
    d.again.set_visible(!ask);
    d.kind.replace(kind);
}

pub fn show_error(d: &SignInDialog, text: &str) {
    d.error.set_label(text);
    d.error.set_visible(!text.is_empty());
}

/// Reads and checks what was typed. The fields keep their text until the
/// dialog is done (`clear_fields`), so a refused current password doesn't
/// cost the new one.
pub fn choice(d: &SignInDialog) -> Result<Choice, String> {
    let kind = d.kind.borrow().clone();
    let remember = d.remember.is_active();
    let password = d.password.text().to_string();
    let c = match kind {
        Kind::Ask { user } => {
            if password.is_empty() {
                return Err("Type the remote desktop password.".into());
            }
            Choice {
                sign_in: SignIn { user, password },
                current: None,
                remember,
            }
        }
        Kind::Create { .. } | Kind::Change { .. } => {
            let current = match kind {
                Kind::Change { .. } => {
                    let c = d.current.text().to_string();
                    if c.is_empty() {
                        return Err("Type the current remote desktop password.".into());
                    }
                    Some(c)
                }
                _ => None,
            };
            let user = d.user.text().trim().to_string();
            sh::check_sign_in(&user, &password, &d.again.text())?;
            Choice {
                sign_in: SignIn { user, password },
                current,
                remember,
            }
        }
    };
    Ok(c)
}

/// Empties the password fields (when the dialog is done with them).
pub fn clear_fields(d: &SignInDialog) {
    for e in [&d.current, &d.password, &d.again] {
        e.set_text("");
    }
}

/// Sunshine for one caller: gm-system, or the stand-in in `fake`, which
/// records in `calls` (a file in that folder).
#[derive(Clone)]
pub struct Sun {
    pub fake: Option<PathBuf>,
    pub calls: &'static str,
}

fn digest(password: &str) -> String {
    glib::compute_checksum_for_string(glib::ChecksumType::Sha256, password)
        .map(|d| d.to_string())
        .unwrap_or_default()
}

fn read_json(path: &Path) -> serde_json::Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn other(e: impl std::fmt::Display) -> SunError {
    SunError::Other(e.to_string())
}

impl Sun {
    fn record(&self, line: &str) {
        if let Some(dir) = &self.fake {
            let _ = apps_page::append_line(&dir.join(self.calls), line);
        }
    }

    /// The remote desktop user name, when Sunshine has a sign-in.
    pub fn user(&self) -> Option<String> {
        match &self.fake {
            Some(dir) => {
                sh::state_user(&std::fs::read_to_string(dir.join("sunshine_state.json")).ok()?)
            }
            None => ss::sunshine_user(),
        }
    }

    fn fake_check(dir: &Path, s: &SignIn) -> Result<(), SunError> {
        let v = read_json(&dir.join("sunshine_state.json"));
        match v.get("username").and_then(|u| u.as_str()) {
            None => Err(SunError::NoSignIn),
            Some(u) if u == s.user && v["check"] == digest(&s.password) => Ok(()),
            Some(_) => Err(SunError::Wrong),
        }
    }

    fn fake_set(&self, dir: &Path, s: &SignIn) {
        let mut v = read_json(&dir.join("sunshine_state.json"));
        v["username"] = s.user.clone().into();
        v["check"] = digest(&s.password).into();
        let _ = std::fs::write(dir.join("sunshine_state.json"), v.to_string());
        self.record(&format!("sunshine sign-in {}", s.user));
    }

    fn fake_fail(dir: &Path) -> Result<(), SunError> {
        if let Ok(t) = std::fs::read_to_string(dir.join("sharing-fails")) {
            let _ = std::fs::remove_file(dir.join("sharing-fails"));
            return Err(SunError::Other(t.trim().to_string()));
        }
        Ok(())
    }

    /// Creates the first sign-in (SI1).
    pub async fn create(&self, s: SignIn) -> Result<(), SunError> {
        match &self.fake {
            Some(dir) => {
                Self::fake_fail(dir)?;
                if self.user().is_some() {
                    return Err(other("Remote desktop already has a sign-in."));
                }
                self.fake_set(dir, &s);
                Ok(())
            }
            None => gio::spawn_blocking(move || ss::create_sign_in(&s.user, &s.password))
                .await
                .unwrap_or_else(|_| Err(other(sh::NOT_ANSWERING))),
        }
    }

    /// Changes the sign-in with the current one (SI4).
    pub async fn change(&self, current: SignIn, s: SignIn) -> Result<(), SunError> {
        match &self.fake {
            Some(dir) => {
                Self::fake_check(dir, &current)?;
                self.fake_set(dir, &s);
                Ok(())
            }
            None => gio::spawn_blocking(move || ss::change_sign_in(&current, &s.user, &s.password))
                .await
                .unwrap_or_else(|_| Err(other(sh::NOT_ANSWERING))),
        }
    }

    /// Takes the sign-in out of Sunshine (paired devices kept).
    pub async fn clear(&self) -> Result<(), SunError> {
        match &self.fake {
            Some(dir) => {
                let mut v = read_json(&dir.join("sunshine_state.json"));
                if let Some(o) = v.as_object_mut() {
                    o.remove("username");
                    o.remove("check");
                }
                let _ = std::fs::write(dir.join("sunshine_state.json"), v.to_string());
                self.record("sunshine sign-in cleared");
                Ok(())
            }
            None => gio::spawn_blocking(ss::clear_sign_in)
                .await
                .unwrap_or_else(|_| Err(sh::NOT_ANSWERING.into()))
                .map_err(SunError::Other),
        }
    }

    /// Whether Sunshine takes this sign-in.
    pub async fn check(&self, s: SignIn) -> Result<(), SunError> {
        match &self.fake {
            Some(dir) => Self::fake_check(dir, &s),
            None => gio::spawn_blocking(move || ss::check(&s))
                .await
                .unwrap_or_else(|_| Err(other(sh::NOT_ANSWERING))),
        }
    }

    pub async fn paired(&self, s: SignIn) -> Result<Vec<Paired>, SunError> {
        match &self.fake {
            Some(dir) => {
                Self::fake_check(dir, &s)?;
                Ok(sh::parse_paired(
                    &std::fs::read_to_string(dir.join("sunshine-paired.json")).unwrap_or_default(),
                ))
            }
            None => gio::spawn_blocking(move || ss::paired(&s))
                .await
                .unwrap_or_else(|_| Err(other(sh::NOT_ANSWERING))),
        }
    }

    pub async fn waiting(&self, s: SignIn) -> Result<Vec<Waiting>, SunError> {
        match &self.fake {
            Some(dir) => {
                Self::fake_check(dir, &s)?;
                Ok(sh::parse_waiting(
                    &std::fs::read_to_string(dir.join("sunshine-waiting.json")).unwrap_or_default(),
                ))
            }
            None => gio::spawn_blocking(move || ss::waiting(&s))
                .await
                .unwrap_or_else(|_| Err(other(sh::NOT_ANSWERING))),
        }
    }

    pub async fn pair(
        &self,
        s: SignIn,
        id: String,
        pin: String,
        name: String,
    ) -> Result<(), SunError> {
        match &self.fake {
            Some(dir) => {
                Self::fake_fail(dir)?;
                Self::fake_check(dir, &s)?;
                let want = std::fs::read_to_string(dir.join("sunshine-pin")).unwrap_or_default();
                if want.trim() != pin {
                    return sh::api_result("{\"status\":false}").map_err(SunError::Other);
                }
                let mut paired = read_json(&dir.join("sunshine-paired.json"));
                if paired.get("named_certs").is_none() {
                    paired = serde_json::json!({"named_certs": [], "status": true});
                }
                if let Some(a) = paired["named_certs"].as_array_mut() {
                    a.push(serde_json::json!({"name": name, "uuid": format!("uuid-{id}")}));
                }
                let _ = std::fs::write(dir.join("sunshine-paired.json"), paired.to_string());
                let _ = std::fs::write(dir.join("sunshine-waiting.json"), "{\"pairings\":[]}");
                self.record(&format!("pair {id} {name}"));
                Ok(())
            }
            None => gio::spawn_blocking(move || ss::pair(&s, &id, &pin, &name))
                .await
                .unwrap_or_else(|_| Err(other(sh::NOT_ANSWERING))),
        }
    }

    pub async fn unpair(&self, s: SignIn, uuid: String) -> Result<(), SunError> {
        match &self.fake {
            Some(dir) => {
                Self::fake_fail(dir)?;
                Self::fake_check(dir, &s)?;
                let mut paired = read_json(&dir.join("sunshine-paired.json"));
                if let Some(a) = paired["named_certs"].as_array_mut() {
                    a.retain(|d| d["uuid"] != uuid.as_str());
                }
                let _ = std::fs::write(dir.join("sunshine-paired.json"), paired.to_string());
                self.record(&format!("forget {uuid}"));
                Ok(())
            }
            None => gio::spawn_blocking(move || ss::unpair(&s, &uuid))
                .await
                .unwrap_or_else(|_| Err(other(sh::NOT_ANSWERING))),
        }
    }

    /// The password remembered in the keyring for `user`.
    pub async fn remembered(&self, user: String) -> Option<String> {
        match &self.fake {
            Some(dir) => read_json(&dir.join("keyring.json"))
                .get(&user)
                .and_then(|p| p.as_str())
                .map(str::to_string),
            None => gio::spawn_blocking(move || ss::remembered(&user))
                .await
                .ok()
                .flatten(),
        }
    }

    /// Remembers the password in the keyring (the person ticked the box).
    pub async fn remember(&self, s: SignIn) -> Result<(), String> {
        match &self.fake {
            Some(dir) => {
                if dir.join("keyring-refuses").exists() {
                    return Err(sh::KEYRING_REFUSED.into());
                }
                let mut v = read_json(&dir.join("keyring.json"));
                v[s.user.as_str()] = s.password.clone().into();
                let _ = std::fs::write(dir.join("keyring.json"), v.to_string());
                self.record(&format!("keyring store {}", s.user));
                Ok(())
            }
            None => gio::spawn_blocking(move || ss::remember(&s.user, &s.password))
                .await
                .unwrap_or_else(|_| Err(sh::KEYRING_REFUSED.into())),
        }
    }

    /// Forgets a remembered password.
    pub fn forget_remembered(&self, user: &str) {
        match &self.fake {
            Some(dir) => {
                let mut v = read_json(&dir.join("keyring.json"));
                if let Some(o) = v.as_object_mut()
                    && o.remove(user).is_some()
                {
                    let _ = std::fs::write(dir.join("keyring.json"), v.to_string());
                    self.record(&format!("keyring clear {user}"));
                }
            }
            None => {
                let user = user.to_string();
                gio::spawn_blocking(move || ss::forget_remembered(&user));
            }
        }
    }

    /// Whether the sign-in is the one Gimbal Manager made before 0.42.0.
    pub async fn made_for_the_person(&self) -> bool {
        match &self.fake {
            Some(dir) => {
                self.user().as_deref() == Some("gimbal") && dir.join("old-keyring").exists()
            }
            None => gio::spawn_blocking(ss::made_for_the_person)
                .await
                .unwrap_or(false),
        }
    }

    /// Removes what Gimbal Manager kept of the sign-in it made.
    pub async fn remove_old(&self) {
        match &self.fake {
            Some(dir) => {
                let _ = std::fs::remove_file(dir.join("old-keyring"));
                self.record("old sign-in removed");
            }
            None => {
                let _ = gio::spawn_blocking(ss::remove_old).await;
            }
        }
    }

    /// At start: deletes the old plain-text password file (SI3).
    pub fn drop_old_password_file(&self) {
        match &self.fake {
            Some(dir) => {
                let f = dir.join("sunshine-password");
                if f.exists() {
                    let _ = std::fs::write(dir.join("old-keyring"), "");
                    let _ = std::fs::remove_file(f);
                }
            }
            None => {
                gio::spawn_blocking(|| ss::drop_old_password_file(&ss::old_password_file()));
            }
        }
    }

    /// Starts or stops Sunshine.
    pub async fn run(&self, on: bool) {
        match &self.fake {
            Some(_) => self.record(if on {
                "sunshine start"
            } else {
                "sunshine stop"
            }),
            None => {
                let _ = gio::spawn_blocking(move || ss::run_sunshine(on)).await;
            }
        }
    }

    /// Creates the sign-in (taking an old one out first when `replace`),
    /// then remembers it if asked. The keyring's refusal comes back as a
    /// note: the sign-in itself was made.
    pub async fn create_and_remember(
        &self,
        c: &Choice,
        replace: bool,
    ) -> Result<Option<String>, SunError> {
        if replace {
            self.clear().await?;
        }
        self.create(c.sign_in.clone()).await?;
        Ok(self.maybe_remember(c).await)
    }

    /// Remembers the sign-in if the box was ticked; the keyring's refusal
    /// as words.
    pub async fn maybe_remember(&self, c: &Choice) -> Option<String> {
        if c.remember {
            self.remember(c.sign_in.clone()).await.err()
        } else {
            None
        }
    }
}
