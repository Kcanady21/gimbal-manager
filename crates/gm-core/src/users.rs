// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Users (gimbal-manager-prompts/M11-users.md): `users.json`
//! (your name, other people, automatic login; UA2), usernames made from
//! names and checked, and password strength in words. Passwords are never
//! part of `users.json`, a log or a message here.

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "users.json";

/// Someone other than the installer's account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Person {
    pub username: String,
    pub name: String,
    /// In wheel: sudo, polkit's admin prompts, gimbald (UA6).
    pub admin: bool,
}

/// `users.json` beside `configuration.nix` (schema 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UsersFile {
    pub version: u32,
    /// Your full name (the installer's account). NixOS puts the declared
    /// name back at every switch (step 0), so it lives here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub people: Vec<Person>,
    /// Who logs in automatically, if anyone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autologin: Option<String>,
}

/// Passwords on their way to gimbald: printed as `<hidden>`, never their
/// text.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<hidden>")
    }
}

/// Names the system keeps for itself.
const RESERVED: &[&str] = &[
    "root",
    "nobody",
    "daemon",
    "bin",
    "sys",
    "adm",
    "lp",
    "mail",
    "news",
    "uucp",
    "operator",
    "games",
    "ftp",
    "sshd",
    "messagebus",
    "polkituser",
    "systemd",
    "greeter",
    "nixbld",
    "avahi",
    "rtkit",
    "geoclue",
    "pipewire",
    "nscd",
    "fwupd-refresh",
    "tailscale",
    "admin",
    "users",
    "wheel",
];

/// A username as NixOS and `useradd` allow it: lower-case letters, digits,
/// `_` and `-`, starting with a letter or `_`, at most 32.
pub fn username_ok(u: &str) -> bool {
    let mut c = u.chars();
    matches!(c.next(), Some(f) if f.is_ascii_lowercase() || f == '_')
        && u.len() <= 32
        && u.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !RESERVED.contains(&u)
        && !u.starts_with("nixbld")
        && !u.starts_with("systemd-")
}

/// A username from a name: "Ada Lovelace" → "ada"; taken → "ada2".
pub fn username_for(name: &str, taken: &[String]) -> String {
    let first: String = name
        .split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .filter_map(|c| {
            let c = c.to_ascii_lowercase();
            (c.is_ascii_lowercase() || c.is_ascii_digit()).then_some(c)
        })
        .collect();
    let base = if first.is_empty() || !first.starts_with(|c: char| c.is_ascii_lowercase()) {
        format!("user{first}")
    } else {
        first
    };
    let base: String = base.chars().take(28).collect();
    let free = |u: &str| !taken.iter().any(|t| t == u) && username_ok(u);
    if free(&base) {
        return base;
    }
    (2..1000)
        .map(|n| format!("{base}{n}"))
        .find(|u| free(u))
        .unwrap_or(base)
}

/// A full name as it can sit in /etc/passwd and Nix (no colon, newline or
/// quote characters).
pub fn name_ok(n: &str) -> bool {
    let n = n.trim();
    !n.is_empty() && n.len() <= 100 && !n.chars().any(|c| c.is_control() || ":\"\\$`".contains(c))
}

impl UsersFile {
    pub fn parse(text: &str) -> Result<UsersFile, String> {
        let f: UsersFile = serde_json::from_str(text).map_err(|e| format!("users.json: {e}"))?;
        if f.version != 1 {
            return Err(format!("users.json: version {} isn't known", f.version));
        }
        Ok(f)
    }

    pub fn to_json(&self) -> String {
        let mut f = self.clone();
        f.version = 1;
        serde_json::to_string_pretty(&f).unwrap_or_default() + "\n"
    }

    /// Checked before gimbald writes it. `me` is the installer's account.
    pub fn check(&self, me: &str) -> Result<(), String> {
        if let Some(n) = &self.name
            && !name_ok(n)
        {
            return Err("Your name can't be empty or use : \" \\ $ or `.".into());
        }
        let mut seen: Vec<&str> = vec![me];
        for p in &self.people {
            if !username_ok(&p.username) {
                return Err(format!(
                    "“{}” can't be a username: lower-case letters, digits, - and _, starting with a letter.",
                    p.username
                ));
            }
            if seen.contains(&p.username.as_str()) {
                return Err(format!("“{}” is already someone's username.", p.username));
            }
            if !name_ok(&p.name) {
                return Err(format!(
                    "{}'s name can't be empty or use : \" \\ $ or `.",
                    p.username
                ));
            }
            seen.push(&p.username);
        }
        if let Some(a) = &self.autologin
            && !seen.contains(&a.as_str())
        {
            return Err(format!("{a} isn't someone on this computer."));
        }
        Ok(())
    }

    /// What changed, in words, for History and the job's message.
    pub fn changes(old: &UsersFile, new: &UsersFile) -> Vec<String> {
        let mut out = Vec::new();
        if old.name != new.name
            && let Some(n) = &new.name
        {
            out.push(format!("Your name: {n}"));
        }
        for p in &new.people {
            let kind = if p.admin { "administrator" } else { "standard" };
            match old.people.iter().find(|o| o.username == p.username) {
                None => out.push(format!("Added {} ({kind})", p.name)),
                Some(o) if o.admin != p.admin => out.push(format!("{} is now {kind}", p.name)),
                Some(o) if o.name != p.name => {
                    out.push(format!("Renamed {} to {}", o.name, p.name))
                }
                _ => {}
            }
        }
        for o in &old.people {
            if !new.people.iter().any(|p| p.username == o.username) {
                out.push(format!("Removed {}", o.name));
            }
        }
        if old.autologin != new.autologin {
            out.push(match &new.autologin {
                Some(a) => format!("Automatic login: {a}"),
                None => "Automatic login off".into(),
            });
        }
        out
    }
}

/// How strong a new password looks: (good enough, words). Never stored.
pub fn strength(password: &str, username: &str) -> (bool, &'static str) {
    const COMMON: &[&str] = &[
        "password", "123456", "12345678", "qwerty", "letmein", "welcome", "iloveyou", "admin",
        "abc123", "monkey", "dragon", "111111", "sunshine", "football",
    ];
    let lower = password.to_lowercase();
    if password.len() < 8 {
        return (false, "Too short: use at least 8 characters");
    }
    if COMMON.iter().any(|c| lower.contains(c))
        || (!username.is_empty() && lower.contains(&username.to_lowercase()))
    {
        return (false, "Too easy to guess");
    }
    let kinds = [
        password.chars().any(|c| c.is_ascii_lowercase()),
        password.chars().any(|c| c.is_ascii_uppercase()),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .iter()
    .filter(|k| **k)
    .count();
    match (password.len(), kinds) {
        (16.., _) | (12.., 3..) => (true, "Strong"),
        (_, 1) => (true, "Fair: a longer one is stronger"),
        _ => (true, "Good"),
    }
}

/// Someone with an account, as the page shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Account {
    pub username: String,
    pub name: String,
    pub admin: bool,
    /// The installer's account (yours, if you're it).
    pub main: bool,
    pub logged_in: bool,
}

/// Why someone can't be removed now (UA3), in words.
pub fn cant_remove(who: &Account, me: &str, accounts: &[Account]) -> Option<String> {
    if who.username == me {
        return Some("You can't remove yourself.".into());
    }
    if who.main {
        return Some(format!(
            "{} set up this computer; that account stays.",
            who.name
        ));
    }
    if who.logged_in {
        return Some(format!(
            "{} is logged in now. They need to log out first.",
            who.name
        ));
    }
    if who.admin && accounts.iter().filter(|a| a.admin).count() <= 1 {
        return Some("The last administrator can't be removed.".into());
    }
    None
}

/// fprintd's finger names in words: "right-index-finger" → "Right index finger".
pub fn finger_words(f: &str) -> String {
    let w = f.replace('-', " ");
    let mut c = w.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The fingers offered for a new one, in order, skipping enrolled ones.
pub const FINGERS: [&str; 10] = [
    "right-index-finger",
    "left-index-finger",
    "right-thumb",
    "left-thumb",
    "right-middle-finger",
    "left-middle-finger",
    "right-ring-finger",
    "left-ring-finger",
    "right-little-finger",
    "left-little-finger",
];

/// fprintd's `EnrollStatus` results in words: (words, done, ok).
pub fn enroll_words(result: &str) -> (&'static str, bool, bool) {
    match result {
        "enroll-stage-passed" => (
            "Good. Lift your finger and touch the sensor again.",
            false,
            true,
        ),
        "enroll-retry-scan" => ("Touch the sensor again.", false, true),
        "enroll-swipe-too-short" => ("Too quick. Try again, a little slower.", false, true),
        "enroll-finger-not-centered" => {
            ("Put your finger in the middle of the sensor.", false, true)
        }
        "enroll-remove-and-retry" => ("Lift your finger, then try again.", false, true),
        "enroll-completed" => ("Done. This finger can unlock the computer.", true, true),
        "enroll-duplicate" => ("That finger is already added.", true, false),
        "enroll-data-full" => ("The reader can't hold more fingers.", true, false),
        "enroll-disconnected" => ("The reader was disconnected.", true, false),
        _ => (
            "The reader couldn't add the finger. Try again.",
            true,
            false,
        ),
    }
}

/// `passwd`'s answer in words (it runs through a pseudo-terminal).
pub fn passwd_words(output: &str, ok: bool) -> Result<(), String> {
    if ok && output.contains("updated successfully") {
        return Ok(());
    }
    let o = output.to_lowercase();
    Err(
        if o.contains("authentication token manipulation") || o.contains("authentication failure") {
            "The current password isn't right.".into()
        } else if o.contains("too similar")
            || o.contains("same as the old")
            || o.contains("unchanged")
        {
            "The new password is too like the current one.".into()
        } else if o.contains("too short") || o.contains("bad password") {
            "The new password was refused as too weak.".into()
        } else {
            "The password wasn't changed.".into()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_both_ways_and_checked() {
        let f = UsersFile {
            version: 1,
            name: Some("Kyle Canady".into()),
            people: vec![Person {
                username: "ada".into(),
                name: "Ada Lovelace".into(),
                admin: false,
            }],
            autologin: None,
        };
        let j = f.to_json();
        assert!(!j.contains("autologin"), "{j}");
        assert_eq!(UsersFile::parse(&j).unwrap(), f);
        f.check("kyle").unwrap();
        assert!(UsersFile::parse(&j.replace("\"version\": 1", "\"version\": 3")).is_err());
        let mut bad = f.clone();
        bad.people[0].username = "Ada".into();
        assert!(
            bad.check("kyle")
                .unwrap_err()
                .contains("can't be a username")
        );
        bad.people[0].username = "kyle".into();
        assert!(bad.check("kyle").unwrap_err().contains("already someone's"));
        bad.people[0].username = "root".into();
        assert!(bad.check("kyle").is_err());
        let mut bad = f.clone();
        bad.name = Some("Evil\"; rm".into());
        assert!(bad.check("kyle").is_err());
        let mut bad = f.clone();
        bad.autologin = Some("bob".into());
        assert_eq!(
            bad.check("kyle").unwrap_err(),
            "bob isn't someone on this computer."
        );
        bad.autologin = Some("kyle".into());
        bad.check("kyle").unwrap();
    }

    #[test]
    fn usernames_and_changes() {
        assert_eq!(username_for("Ada Lovelace", &[]), "ada");
        assert_eq!(username_for("Ada B", &["ada".into()]), "ada2");
        assert_eq!(username_for("Zoë", &[]), "zo");
        assert_eq!(username_for("42", &[]), "user42");
        assert_eq!(username_for("root beer", &[]), "root2");
        assert!(username_ok("ada-b_2"));
        assert!(!username_ok("2ada") && !username_ok("nixbld3") && !username_ok(""));
        let old = UsersFile {
            version: 1,
            people: vec![Person {
                username: "ada".into(),
                name: "Ada".into(),
                admin: false,
            }],
            ..UsersFile::default()
        };
        let new = UsersFile {
            version: 1,
            name: Some("Kyle".into()),
            people: vec![
                Person {
                    username: "ada".into(),
                    name: "Ada".into(),
                    admin: true,
                },
                Person {
                    username: "bob".into(),
                    name: "Bob".into(),
                    admin: false,
                },
            ],
            autologin: Some("kyle".into()),
        };
        assert_eq!(
            UsersFile::changes(&old, &new),
            vec![
                "Your name: Kyle",
                "Ada is now administrator",
                "Added Bob (standard)",
                "Automatic login: kyle"
            ]
        );
        assert_eq!(UsersFile::changes(&new, &old)[1], "Removed Bob");
    }

    #[test]
    fn fingers_and_passwd_in_words() {
        assert_eq!(finger_words("right-index-finger"), "Right index finger");
        assert_eq!(
            enroll_words("enroll-completed"),
            ("Done. This finger can unlock the computer.", true, true)
        );
        assert!(!enroll_words("enroll-stage-passed").1);
        assert!(!enroll_words("enroll-duplicate").2);
        assert!(!enroll_words("something-new").2);
        assert_eq!(
            passwd_words("passwd: password updated successfully", true),
            Ok(())
        );
        assert_eq!(
            passwd_words("passwd: Authentication token manipulation error", false).unwrap_err(),
            "The current password isn't right."
        );
        assert_eq!(
            passwd_words("", false).unwrap_err(),
            "The password wasn't changed."
        );
    }

    #[test]
    fn strength_and_removal_rules() {
        assert_eq!(
            strength("short", "ada").1,
            "Too short: use at least 8 characters"
        );
        assert_eq!(strength("mypassword1", "ada").1, "Too easy to guess");
        assert_eq!(strength("ada-is-here", "ada").1, "Too easy to guess");
        assert_eq!(
            strength("lowercaseonly", "x").1,
            "Fair: a longer one is stronger"
        );
        assert_eq!(strength("Correct-Horse9", "x").1, "Strong");
        assert!(strength("Good4you", "x").0);
        let me = Account {
            username: "kyle".into(),
            name: "Kyle".into(),
            admin: true,
            main: true,
            logged_in: true,
        };
        let ada = Account {
            username: "ada".into(),
            name: "Ada".into(),
            admin: true,
            ..Account::default()
        };
        let all = vec![me.clone(), ada.clone()];
        assert_eq!(
            cant_remove(&me, "kyle", &all).unwrap(),
            "You can't remove yourself."
        );
        assert_eq!(cant_remove(&ada, "kyle", &all), None);
        let busy = Account {
            logged_in: true,
            ..ada.clone()
        };
        assert!(
            cant_remove(&busy, "kyle", &all)
                .unwrap()
                .contains("logged in")
        );
        // Ada is the only administrator when the main account isn't one.
        let lone = vec![
            Account {
                admin: false,
                ..me.clone()
            },
            ada.clone(),
        ];
        assert_eq!(
            cant_remove(&ada, "kyle", &lone).unwrap(),
            "The last administrator can't be removed."
        );
        assert!(
            cant_remove(&me, "ada", &all)
                .unwrap()
                .contains("set up this computer")
        );
    }
}
