// SPDX-License-Identifier: GPL-3.0-or-later
//! Boot menu names (gimbal-manager-prompts/M27-boot-menu-names.md).
//!
//! nixpkgs' `limine-install.py` writes `/boot/limine/limine.conf` with
//! earlier systems titled `//Generation N`, under `/+<distro> generations`,
//! each with a `comment:` (shown at the bottom of the screen when the entry
//! is selected). `rename` puts plain words there instead (BM1):
//!
//! - titles: "Dec 8 08:25 · Set up Mullvad VPN" (the date and History's
//!   words for that system);
//! - the heading: "Earlier systems";
//! - comments: "System 342 · Linux 7.3.6 · Gimbal OS 8ce6465", and for the
//!   top entry "System 343 in use · <what> · Linux 7.3.6".
//!
//! Only those lines change, and only inside the "boot entries start/end
//! here" block (BM5): kernels, hashes and command lines stay byte for byte.
//! Already renamed entries are found again by their comment's "System N",
//! so running it twice gives the same file. Names are printable ASCII plus
//! `·` (BM3): seen in the build VM, Limine's font draws `·` and `é` but
//! shows `…` as a dot and `✓` as `√`, so everything else is folded.

use std::collections::BTreeMap;

use crate::generations::{self as gens, Generation, Record};

/// The heading over the earlier systems.
pub const HEADING: &str = "Earlier systems";
/// The longest title and comment (BM3).
pub const MAX_TITLE: usize = 60;
pub const MAX_COMMENT: usize = 100;
/// Between the parts of a name.
const SEP: &str = " · ";

/// Printable ASCII and `·` only: common punctuation folded, anything else
/// `?`, control characters dropped.
pub fn ascii(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            ' '..='~' | '·' => out.push(c),
            '–' | '—' => out.push('-'),
            '…' => out.push_str("..."),
            '‘' | '’' | '′' => out.push('\''),
            '“' | '”' | '″' => out.push('"'),
            '\u{a0}' | '\t' => out.push(' '),
            c if c.is_control() => {}
            _ => out.push('?'),
        }
    }
    out
}

/// At most `max` characters, cut with "...".
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(3)).collect();
    format!(
        "{}...",
        kept.trim_end_matches([' ', ',', ';', ':', '-', '·'])
    )
}

/// What made system `n`, in History's words (BM2): a go-back's origin, the
/// last line with its full stop dropped and "(+N more)" for the others.
pub fn what(n: u32, records: &BTreeMap<u32, Record>) -> String {
    match records.get(&gens::origin(n, records)) {
        Some(r) if !r.what.is_empty() => {
            let last = r.what.last().map(String::as_str).unwrap_or("");
            let last = last.trim().trim_end_matches('.').trim();
            match r.what.len() {
                1 => last.to_string(),
                k => format!("{last} (+{} more)", k - 1),
            }
        }
        _ if n == 1 => "First system".to_string(),
        _ => "Changed outside Gimbal Manager".to_string(),
    }
}

/// A title: "<date> · <what>", ASCII and `·`, no line-leading menu marks.
pub fn title(date: &str, what: &str) -> String {
    let what = ascii(what);
    let what = what.trim().trim_start_matches(['/', '+', '#']).trim();
    cut(&format!("{}{SEP}{what}", ascii(date)), MAX_TITLE)
}

fn comment(parts: &[String]) -> String {
    let text: Vec<String> = parts
        .iter()
        .map(|p| ascii(p).trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    cut(&text.join(SEP), MAX_COMMENT)
}

/// The number an entry stands for: its title ("Generation N") or, when
/// already renamed, its comment ("System N").
fn number_of(title_line: &str, comment_line: Option<&str>) -> Option<u32> {
    let t = title_line.trim_start_matches('/');
    if let Some(n) = t
        .strip_prefix("Generation ")
        .and_then(|r| r.trim().parse().ok())
    {
        return Some(n);
    }
    let c = comment_line?.strip_prefix("comment:")?.trim();
    let rest = c
        .strip_prefix("Generation ")
        .or_else(|| c.strip_prefix("System "))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// "7.3.6" from "… (Linux 7.3.6) …" or "… - Linux 7.3.6 - …".
fn kernel_of(comment_line: &str) -> Option<String> {
    let i = comment_line.find("Linux ")?;
    let v: String = comment_line[i + 6..]
        .chars()
        .take_while(|c| !matches!(c, ')' | ' ' | ','))
        .collect();
    (!v.is_empty()).then_some(v)
}

fn rev_of(n: u32, records: &BTreeMap<u32, Record>) -> Option<String> {
    records
        .get(&n)
        .and_then(|r| r.rev.as_deref())
        .map(|r| format!("Gimbal OS {}", r.get(..7).unwrap_or(r)))
}

/// `limine.conf` with plain names (BM1). `date(seconds)` gives the local
/// "Dec 8 08:25"; a generation's time is its record's, else its link's.
pub fn rename(
    conf: &str,
    generations: &[Generation],
    records: &BTreeMap<u32, Record>,
    date: &dyn Fn(i64) -> String,
) -> String {
    let lines: Vec<&str> = conf.split('\n').collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with("# ") && l.ends_with(" boot entries start here"));
    let end = lines
        .iter()
        .position(|l| l.starts_with("# ") && l.ends_with(" boot entries end here"))
        .unwrap_or(lines.len());
    let Some(start) = start else {
        return conf.to_string();
    };
    let time_of = |n: u32| {
        records
            .get(&n)
            .map(|r| r.time)
            .filter(|t| *t > 0)
            .or_else(|| generations.iter().find(|g| g.number == n).map(|g| g.time))
            .unwrap_or(0)
    };
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut i = start + 1;
    while i < end.min(lines.len()) {
        let line = lines[i];
        let next = lines
            .get(i + 1)
            .copied()
            .filter(|l| l.starts_with("comment:"));
        let depth = line.chars().take_while(|c| *c == '/').count();
        let rest = &line[depth..];
        if depth == 1 && rest.starts_with('+') {
            // The group heading (not other profiles' groups).
            if rest.ends_with(" generations") || rest == format!("+{HEADING}") {
                out[i] = format!("/+{HEADING}");
            }
        } else if depth == 1 && !rest.is_empty() {
            // The top entry, the system in use: only its comment.
            if let (Some(c), Some(n)) = (next, number_of("", next)) {
                let mut parts = vec![format!("System {n} in use"), what(n, records)];
                parts.extend(kernel_of(c).map(|k| format!("Linux {k}")));
                out[i + 1] = format!("comment: {}", comment(&parts));
            }
        } else if depth == 2
            && !rest.contains(" with Xen ")
            && let (Some(c), Some(n)) = (next, number_of(line, next))
        {
            out[i] = format!("//{}", title(&date(time_of(n)), &what(n, records)));
            let mut parts = vec![format!("System {n}")];
            parts.extend(kernel_of(c).map(|k| format!("Linux {k}")));
            parts.extend(rev_of(n, records));
            out[i + 1] = format!("comment: {}", comment(&parts));
        }
        i += 1;
    }
    out.join("\n")
}

/// Where nixpkgs' Limine installer writes the menu.
pub const CONF: &str = "/boot/limine/limine.conf";

/// Renames the menu in `conf` from the profile's generations and the
/// records in `records_dir` (BM6). `Ok(false)` when nothing changed or
/// there's no menu (the live ISO). Written through a temporary file,
/// synced, then renamed over the old one.
pub fn apply(
    conf: &std::path::Path,
    profile: &std::path::Path,
    records_dir: &std::path::Path,
    date: &dyn Fn(i64) -> String,
) -> Result<bool, String> {
    use std::io::Write;
    let old = match std::fs::read_to_string(conf) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("couldn't read {}: {e}", conf.display())),
    };
    let new = rename(
        &old,
        &gens::list(profile),
        &gens::records(records_dir),
        date,
    );
    if new == old {
        return Ok(false);
    }
    let tmp = conf.with_extension("conf.gimbal-tmp");
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(new.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, conf)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("couldn't write {}: {e}", conf.display())
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const CONF: &str = "timeout: 5
default_entry: 1
interface_branding: Gimbal OS

# Gimbal OS boot entries start here
/Gimbal OS
comment: Generation 343, Gimbal OS Zokor 26.11.20261128.8ce6465 (Linux 7.3.6), built on 2026-12-08 08:27:39
protocol: linux
kernel_path: boot():/limine/kernels/a-linux-7.3.6-bzImage#1807a0
cmdline: init=/nix/store/j07-nixos-system/init quiet
/+Gimbal OS generations
//Generation 343
comment: Gimbal OS Zokor 26.11.20261128.8ce6465 (Linux 7.3.6), built on 2026-12-08 08:27:39
protocol: linux
kernel_path: boot():/limine/kernels/a-linux-7.3.6-bzImage#1807a0
//Generation 342
comment: Gimbal OS Zokor 26.11.20261128.8ce6465 (Linux 7.3.6), built on 2026-12-08 08:25:21
protocol: linux
//Generation 341
comment: Gimbal OS Zokor 26.11.20261128.8ce6465 (Linux 7.2.9), built on 2026-12-08 08:24:27
protocol: linux
//Generation 1
comment: Gimbal OS Zokor 26.11.20261128.8ce6465 (Linux 7.1.0), built on 2026-11-28 18:00:00
protocol: linux

# Gimbal OS boot entries end here

/Something else
comment: Generation 9, kept
//Generation 9
comment: an extra entry";

    fn rec(n: u32, what: &[&str], back_to: Option<u32>) -> (u32, Record) {
        (
            n,
            Record {
                version: 1,
                generation: n,
                time: 1_000 + i64::from(n),
                what: what.iter().map(|w| w.to_string()).collect(),
                back_to,
                rev: Some("4bab49492d43e712".into()),
                ..Record::default()
            },
        )
    }

    fn gen_(n: u32) -> Generation {
        Generation {
            number: n,
            system: PathBuf::from(format!("/nix/store/{n}-system")),
            time: 5_000 + i64::from(n),
        }
    }

    fn date(t: i64) -> String {
        format!("T{t}")
    }

    fn renamed() -> String {
        let records: BTreeMap<u32, Record> = [
            rec(343, &["Set up Mullvad VPN."], None),
            rec(
                342,
                &["Firewall: “KDE Connect” (home networks only)…"],
                None,
            ),
            rec(340, &["Set up Docker.", "Removed Zen."], None),
        ]
        .into();
        let gens: Vec<Generation> = [1, 340, 341, 342, 343].map(gen_).to_vec();
        rename(CONF, &gens, &records, &date)
    }

    #[test]
    fn titles_heading_and_comments_change_and_nothing_else() {
        let out = renamed();
        let changed: Vec<(&str, &str)> = CONF
            .split('\n')
            .zip(out.split('\n'))
            .filter(|(a, b)| a != b)
            .collect();
        let new: Vec<&str> = changed.iter().map(|(_, b)| *b).collect();
        assert_eq!(
            new,
            vec![
                "comment: System 343 in use · Set up Mullvad VPN · Linux 7.3.6",
                "/+Earlier systems",
                "//T1343 · Set up Mullvad VPN",
                "comment: System 343 · Linux 7.3.6 · Gimbal OS 4bab494",
                "//T1342 · Firewall: \"KDE Connect\" (home networks only)...",
                "comment: System 342 · Linux 7.3.6 · Gimbal OS 4bab494",
                "//T5341 · Changed outside Gimbal Manager",
                "comment: System 341 · Linux 7.2.9",
                "//T5001 · First system",
                "comment: System 1 · Linux 7.1.0",
            ]
        );
        // Same number of lines; the extra entry after the block untouched.
        assert_eq!(out.split('\n').count(), CONF.split('\n').count());
        assert!(out.ends_with("//Generation 9\ncomment: an extra entry"));
    }

    #[test]
    fn running_it_again_gives_the_same_file() {
        let records: BTreeMap<u32, Record> = [rec(343, &["Set up Mullvad VPN."], None)].into();
        let gens: Vec<Generation> = [1, 341, 342, 343].map(gen_).to_vec();
        let once = rename(CONF, &gens, &records, &date);
        assert_eq!(rename(&once, &gens, &records, &date), once);
        // A record written later (gimbald, after the menu was installed)
        // renames the already renamed entry.
        let more: BTreeMap<u32, Record> = [
            rec(343, &["Set up Mullvad VPN."], None),
            rec(342, &["Set up Docker."], None),
        ]
        .into();
        let twice = rename(&once, &gens, &more, &date);
        assert!(twice.contains(
            "//T1342 · Set up Docker\ncomment: System 342 · Linux 7.3.6 · Gimbal OS 4bab494"
        ));
        assert_eq!(rename(&twice, &gens, &more, &date), twice);
    }

    #[test]
    fn words_follow_history() {
        let records: BTreeMap<u32, Record> = [
            rec(5, &["Set up Docker.", "Removed Zen.", "Firewall: x."], None),
            rec(7, &["Went back to Dec 7."], Some(5)),
        ]
        .into();
        assert_eq!(what(5, &records), "Firewall: x (+2 more)");
        // A go-back: what it went back to.
        assert_eq!(what(7, &records), "Firewall: x (+2 more)");
        assert_eq!(what(1, &records), "First system");
        assert_eq!(what(9, &records), "Changed outside Gimbal Manager");
    }

    #[test]
    fn odd_names_are_safe_and_short() {
        assert_eq!(
            title("Dec 8 08:25", "/+#Removed Zen\nnow"),
            "Dec 8 08:25 · Removed Zennow"
        );
        assert_eq!(
            title("Dec 8 08:25", "Ünïcode ✓ name"),
            "Dec 8 08:25 · ?n?code ? name"
        );
        let long = title("Dec 8 08:25", &"Set up a very long app name ".repeat(5));
        assert_eq!(long.chars().count(), MAX_TITLE);
        assert!(long.ends_with("..."));
        assert_eq!(ascii("a·b – c…\u{7}"), "a·b - c...");
    }

    #[test]
    fn a_file_without_the_block_is_left_alone() {
        let text = "timeout: 5\n/Other\ncomment: Generation 3, x\n";
        assert_eq!(rename(text, &[], &BTreeMap::new(), &date), text);
    }
}
