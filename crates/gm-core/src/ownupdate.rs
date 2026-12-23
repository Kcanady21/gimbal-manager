// SPDX-License-Identifier: GPL-3.0-or-later
//! An app's own Update button (gimbal-manager-prompts/M54-apps-with-their-
//! own-updater.md, Part B). Electron apps with electron-updater download
//! their new `.deb` and install it with
//! `pkexec --disable-internal-agent /bin/bash -c 'dpkg -i FILE'`. Gimbal's
//! stand-ins for `dpkg` and `pkexec` read that here, and hand FILE to
//! Gimbal Manager. Exactly the forms electron-updater uses are read;
//! anything else is `Other`, and goes to the real command if there is one.

/// The stand-ins, by the name they're called as.
pub const STAND_INS: [&str; 2] = ["dpkg", "pkexec"];

/// What the updaters hear: pkexec's "the person dismissed it". The app
/// stays open and doesn't restart itself as its old version.
pub const HANDED_OVER: i32 = 126;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// Install this `.deb`.
    Install(String),
    /// `apt-get install -f -y`, what an updater tries after `dpkg` failed.
    /// There's nothing to repair.
    Repair,
    Other,
}

/// Reads a stand-in's arguments (`name` is what it was called as).
pub fn parse(name: &str, args: &[String]) -> Ask {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match (name, args.as_slice()) {
        ("dpkg", ["-i" | "--install", file]) => install(file),
        (
            "pkexec",
            ["--disable-internal-agent", "/bin/bash", "-c", line] | ["/bin/bash", "-c", line],
        ) => command(line),
        _ => Ask::Other,
    }
}

fn install(file: &str) -> Ask {
    let plain = file.starts_with('/') && file.ends_with(".deb") && !file.contains(['\n', '\0']);
    if plain {
        Ask::Install(file.to_string())
    } else {
        Ask::Other
    }
}

/// The one line `bash -c` was given.
fn command(line: &str) -> Ask {
    const REPAIR: [&str; 4] = ["apt-get", "install", "-f", "-y"];
    let Some(words) = words(line) else {
        return Ask::Other;
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["dpkg", "-i", file] => install(file),
        // electron-updater 6.3 and older: one line for both.
        ["dpkg", "-i", file, "||", rest @ ..] if rest == REPAIR => install(file),
        ["apt", "install", options @ .., file] if options.iter().all(|o| o.starts_with('-')) => {
            install(file)
        }
        all if all == REPAIR => Ask::Repair,
        _ => Ask::Other,
    }
}

/// A command line's words, with `\` before a character that means itself.
/// `None` when it holds anything else a shell would act on (quotes, `;`,
/// `$`…), except `||` as a word of its own.
fn words(line: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' => out.extend(word.take()),
            '\\' => word.get_or_insert_default().push(chars.next()?),
            '|' if word.is_none() && chars.next_if_eq(&'|').is_some() => {
                if chars.peek().is_some_and(|n| *n != ' ') {
                    return None;
                }
                out.push("||".into());
            }
            c if c.is_control() || "'\"`$;&|<>(){}[]*?!#~".contains(c) => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(name: &str, args: &[&str]) -> Ask {
        parse(
            name,
            &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        )
    }

    fn bash(line: &str) -> Ask {
        ask(
            "pkexec",
            &["--disable-internal-agent", "/bin/bash", "-c", line],
        )
    }

    const FILE: &str = "/home/k/.cache/le-chat-desktop-updater/pending/vibe-1.14.0-amd64-linux.deb";

    #[test]
    fn what_electron_updater_asks() {
        let it = Ask::Install(FILE.into());
        assert_eq!(ask("dpkg", &["-i", FILE]), it);
        assert_eq!(bash(&format!("dpkg -i {FILE}")), it);
        assert_eq!(
            ask("pkexec", &["/bin/bash", "-c", &format!("dpkg -i {FILE}")]),
            it
        );
        assert_eq!(
            bash(&format!("dpkg -i {FILE} || apt-get install -f -y")),
            it,
            "older versions"
        );
        assert_eq!(
            bash(&format!(
                "apt install -y --allow-unauthenticated --allow-downgrades --allow-change-held-packages {FILE}"
            )),
            it
        );
        // It puts a backslash before spaces and symbols in the path.
        assert_eq!(
            bash(r"dpkg -i /home/k/My\ Apps\ \(new\)/a\&b.deb"),
            Ask::Install("/home/k/My Apps (new)/a&b.deb".into())
        );
        assert_eq!(bash("apt-get install -f -y"), Ask::Repair);
    }

    #[test]
    fn anything_else_isnt_read() {
        for line in [
            "dpkg -i /a.deb; rm -rf /home/k",
            "dpkg -i /a.deb && curl https://x",
            "dpkg -i /a.deb || rm -rf /home/k",
            "dpkg -i /a.deb ||rm",
            "dpkg -i $(id).deb",
            "dpkg -i '/a b.deb'",
            "dpkg -i /a.deb /b.deb",
            "dpkg -i relative.deb",
            "dpkg -i /a.rpm",
            "dpkg -r vibe",
            "apt install -y vibe",
            "apt install vim /a.deb",
            "dpkg -i /a.deb\nrm x",
            "dpkg -i /a.deb \\",
            "rm -rf /",
            "",
        ] {
            assert_eq!(bash(line), Ask::Other, "{line}");
        }
        assert_eq!(ask("dpkg", &["--version"]), Ask::Other);
        assert_eq!(ask("dpkg", &["-i"]), Ask::Other);
        assert_eq!(ask("pkexec", &["/usr/bin/id"]), Ask::Other);
        assert_eq!(ask("pkexec", &["--user", "x", "/bin/bash"]), Ask::Other);
        assert_eq!(ask("apt-get", &["install", "/a.deb"]), Ask::Other);
    }
}
