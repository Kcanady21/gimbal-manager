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
//! The systems marked as known good (M55 KG9) come from nixpkgs' script as
//! one group each, `/+<distro> profile 'known-good-N'`, after the earlier
//! systems. `rename` puts their entries in one group, "Known good systems",
//! right under the top entry: whoever needs it is looking at a broken
//! computer.
//!
//! Only names, comments and those groups' place change, and only inside the
//! "boot entries start/end here" block (BM5): kernels, hashes and command
//! lines stay byte for byte. Already renamed entries are found again by
//! their comment's "System N", so running it twice gives the same file. Names
//! are printable ASCII plus `·` (BM3): seen in the build VM, Limine's font
//! draws `·` and `é` but shows `…` as a dot and `✓` as `√`, so everything
//! else is folded.

use std::collections::BTreeMap;
use std::path::Path;

use crate::generations::{self as gens, Generation, Record};

/// The heading over the earlier systems.
pub const HEADING: &str = "Earlier systems";
/// The heading over the systems marked as known good (M55).
pub const GOOD_HEADING: &str = "Known good systems";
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
/// last line with its full stop dropped and "(+N more)" for the others. A
/// go-back that outlived its origin (a marked one) speaks for itself.
pub fn what(n: u32, records: &BTreeMap<u32, Record>) -> String {
    match records
        .get(&gens::origin(n, records))
        .or_else(|| records.get(&n))
    {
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

/// How deep in the menu a line is: 1 for `/Gimbal OS`, 2 for `//Generation 3`,
/// 0 for an entry's options.
fn depth(line: &str) -> usize {
    line.chars().take_while(|c| *c == '/').count()
}

/// `lines` cut before each line of `level`; what comes before the first one
/// is a piece of its own, maybe empty.
fn pieces<'a, 'b>(lines: &'b [&'a str], level: usize) -> Vec<&'b [&'a str]> {
    let mut starts: Vec<usize> = vec![0];
    starts.extend(
        lines
            .iter()
            .enumerate()
            .filter(|(_, l)| depth(l) == level)
            .map(|(i, _)| i),
    );
    starts.push(lines.len());
    starts.windows(2).map(|w| &lines[w[0]..w[1]]).collect()
}

/// Whether a group (its heading after the `/`) holds marked systems: nixpkgs'
/// group of one mark's profile, with its number, or `rename`'s own.
fn good_group(heading: &str) -> Option<Option<u32>> {
    if heading.strip_prefix('+') == Some(GOOD_HEADING) {
        return Some(None);
    }
    let (_, profile) = heading.strip_suffix('\'')?.split_once(" profile '")?;
    let number = profile.strip_prefix(gens::MARK_PREFIX)?.parse().ok()?;
    Some(Some(number))
}

/// Which system an entry starts, by its command line's `init=<system>/init`:
/// the number in use when several have it, else the newest.
fn number_by_path(entry: &[&str], generations: &[Generation], current: Option<u32>) -> Option<u32> {
    let system = entry
        .iter()
        .find_map(|l| l.strip_prefix("cmdline:"))?
        .split_whitespace()
        .find_map(|w| w.strip_prefix("init="))?
        .strip_suffix("/init")?;
    generations
        .iter()
        .filter(|g| g.system == Path::new(system))
        .map(|g| g.number)
        .max_by_key(|n| (Some(*n) == current, *n))
}

/// `limine.conf` with plain names (BM1) and the marked systems in one group
/// (KG9). `generations` are all that are kept and `current` the one in use.
/// `date(seconds)` gives the local "Dec 8 08:25"; a generation's time is its
/// record's, else its link's.
pub fn rename(
    conf: &str,
    generations: &[Generation],
    current: Option<u32>,
    records: &BTreeMap<u32, Record>,
    date: &dyn Fn(i64) -> String,
) -> String {
    let lines: Vec<&str> = conf.split('\n').collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with("# ") && l.ends_with(" boot entries start here"));
    let Some(start) = start else {
        return conf.to_string();
    };
    let end = lines
        .iter()
        .position(|l| l.starts_with("# ") && l.ends_with(" boot entries end here"))
        .unwrap_or(lines.len())
        .max(start + 1);
    // Empty lines at the end of the block stay there, whatever moves.
    let used = lines[start + 1..end]
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(start + 1, |i| start + 2 + i);

    let time_of = |n: u32| {
        records
            .get(&n)
            .map(|r| r.time)
            .filter(|t| *t > 0)
            .or_else(|| generations.iter().find(|g| g.number == n).map(|g| g.time))
            .unwrap_or(0)
    };
    // An earlier or marked system's entry: its title and its comment.
    let named = |entry: &[&str], n: u32| -> Vec<String> {
        let mut out: Vec<String> = entry.iter().map(|l| l.to_string()).collect();
        // With specialisations the entry is a group of its own (`//+`).
        let mark = if entry[0].starts_with("//+") { "+" } else { "" };
        out[0] = format!("//{mark}{}", title(&date(time_of(n)), &what(n, records)));
        if let Some(c) = entry.get(1).filter(|l| l.starts_with("comment:")) {
            let mut parts = vec![format!("System {n}")];
            parts.extend(kernel_of(c).map(|k| format!("Linux {k}")));
            parts.extend(rev_of(n, records));
            out[1] = format!("comment: {}", comment(&parts));
        }
        out
    };
    let as_is = |entry: &[&str]| entry.iter().map(|l| l.to_string()).collect::<Vec<_>>();

    let mut top: Vec<String> = Vec::new();
    let mut good: Vec<(Option<u32>, Vec<String>)> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    for section in pieces(&lines[start + 1..used], 1) {
        let Some(heading) = section.first().and_then(|l| l.strip_prefix('/')) else {
            top.extend(as_is(section));
            continue;
        };
        if let Some(profile) = good_group(heading) {
            for entry in pieces(&section[1..], 2)
                .into_iter()
                .filter(|e| !e.is_empty())
            {
                let n = profile.or_else(|| number_of(entry[0], entry.get(1).copied()));
                match n.filter(|_| !entry[0].contains(" with Xen ")) {
                    Some(n) => good.push((Some(n), named(entry, n))),
                    None => good.push((None, as_is(entry))),
                }
            }
        } else if heading.starts_with('+') {
            // The system profile's group; other profiles' stay as they are.
            let own = heading.ends_with(" generations") || heading == format!("+{HEADING}");
            if !own {
                rest.extend(as_is(section));
                continue;
            }
            rest.push(format!("/+{HEADING}"));
            for entry in pieces(&section[1..], 2) {
                let n = entry
                    .get(1)
                    .filter(|l| l.starts_with("comment:"))
                    .filter(|_| !entry[0].contains(" with Xen "))
                    .and_then(|c| number_of(entry[0], Some(c)));
                rest.extend(n.map_or_else(|| as_is(entry), |n| named(entry, n)));
            }
        } else {
            // The top entry, the system in use: only its comment. nixpkgs
            // leaves its number out when a second entry starts the same
            // system (a mark, a go-back), so its path says it first.
            let mut entry = as_is(section);
            if let Some(c) = section.get(1).filter(|l| l.starts_with("comment:"))
                && let Some(n) =
                    number_by_path(section, generations, current).or_else(|| number_of("", Some(c)))
            {
                let mut parts = vec![format!("System {n} in use"), what(n, records)];
                parts.extend(kernel_of(c).map(|k| format!("Linux {k}")));
                entry[1] = format!("comment: {}", comment(&parts));
            }
            top.extend(entry);
        }
    }
    // Newest first. One without a number means a second run, whose order is
    // already right.
    if good.iter().all(|(n, _)| n.is_some()) {
        good.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    }

    let mut out: Vec<String> = as_is(&lines[..=start]);
    out.extend(top);
    if !good.is_empty() {
        out.push(format!("/+{GOOD_HEADING}"));
        out.extend(good.into_iter().flat_map(|(_, entry)| entry));
    }
    out.extend(rest);
    out.extend(as_is(&lines[used..]));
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
        &gens::kept(profile),
        gens::current(profile),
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
        rename(CONF, &gens, Some(343), &records, &date)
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
        let once = rename(CONF, &gens, Some(343), &records, &date);
        assert_eq!(rename(&once, &gens, Some(343), &records, &date), once);
        // A record written later (gimbald, after the menu was installed)
        // renames the already renamed entry.
        let more: BTreeMap<u32, Record> = [
            rec(343, &["Set up Mullvad VPN."], None),
            rec(342, &["Set up Docker."], None),
        ]
        .into();
        let twice = rename(&once, &gens, Some(343), &more, &date);
        assert!(twice.contains(
            "//T1342 · Set up Docker\ncomment: System 342 · Linux 7.3.6 · Gimbal OS 4bab494"
        ));
        assert_eq!(rename(&twice, &gens, Some(343), &more, &date), twice);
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
        // One whose origin is no longer kept.
        assert_eq!(
            what(7, &[records[&7].clone()].map(|r| (7, r)).into()),
            "Went back to Dec 7"
        );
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

    // M55: menus nixpkgs' script wrote for marked systems (testdata/bootmenu).

    /// The systems in those files: 88..=92 in the profile, 71 only marked.
    fn kept() -> Vec<Generation> {
        [
            (71, "b71"),
            (89, "k89"),
            (90, "a90"),
            (91, "b91"),
            (92, "c92"),
        ]
        .map(|(n, name)| Generation {
            number: n,
            system: PathBuf::from(format!(
                "/nix/store/{name}-nixos-system-gimbal-26.11.20261223.a70507a"
            )),
            time: 5_000 + i64::from(n),
        })
        .to_vec()
    }

    fn good(conf: &str) -> String {
        let records: BTreeMap<u32, Record> = [
            rec(71, &["Set up Docker."], None),
            rec(90, &["Installed Zoom, version 6.2."], None),
            rec(92, &["Updated Gimbal OS."], None),
        ]
        .into();
        let once = rename(conf, &kept(), Some(92), &records, &date);
        // Once more, as gimbald does after the menu was installed.
        assert_eq!(rename(&once, &kept(), Some(92), &records, &date), once);
        once
    }

    /// Titles, headings and comments: everything a person reads.
    fn read(conf: &str) -> Vec<&str> {
        conf.split('\n')
            .filter(|l| l.starts_with('/') || l.starts_with("comment:"))
            .collect()
    }

    /// What each entry starts, its option lines: they have to stay byte for
    /// byte and together, wherever the entry goes.
    fn starts(conf: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in conf.split('\n') {
            if l.starts_with('/') {
                out.push(String::new());
            } else if let Some(entry) = out.last_mut()
                && !l.starts_with("comment:")
                && !l.starts_with('#')
                && !l.is_empty()
            {
                entry.push_str(&format!("{l}\n"));
            }
        }
        out.retain(|e| !e.is_empty());
        out.sort();
        out
    }

    const ONE: &str = include_str!("../testdata/bootmenu/one.conf");
    const TWO: &str = include_str!("../testdata/bootmenu/two.conf");
    const THREE: &str = include_str!("../testdata/bootmenu/three-in-use.conf");
    const OTHER: &str = include_str!("../testdata/bootmenu/other-profile.conf");

    const EARLIER: [&str; 9] = [
        "/+Earlier systems",
        "//T1092 · Updated Gimbal OS",
        "comment: System 92 · Linux 7.4.0 · Gimbal OS 4bab494",
        "//T5091 · Changed outside Gimbal Manager",
        "comment: System 91 · Linux 7.4.0",
        "//T1090 · Installed Zoom, version 6.2",
        "comment: System 90 · Linux 7.4.0 · Gimbal OS 4bab494",
        "//T5089 · Changed outside Gimbal Manager",
        "comment: System 89 · Linux 7.3.6",
    ];
    const TOP: [&str; 2] = [
        "/Gimbal OS",
        "comment: System 92 in use · Updated Gimbal OS · Linux 7.4.0",
    ];
    const GOOD_71: [&str; 2] = [
        "//T1071 · Set up Docker",
        "comment: System 71 · Linux 7.3.6 · Gimbal OS 4bab494",
    ];

    #[test]
    fn marked_systems_are_one_group_under_the_top_entry() {
        let one = good(ONE);
        let want = [&TOP[..], &["/+Known good systems"], &GOOD_71, &EARLIER].concat();
        assert_eq!(read(&one), want);

        // Newest first, whatever order the script listed them in.
        let two = good(TWO);
        let want = [
            &TOP[..],
            &["/+Known good systems"],
            &EARLIER[5..7],
            &GOOD_71,
            &EARLIER,
        ]
        .concat();
        assert_eq!(read(&two), want);

        for (before, after) in [(ONE, &one), (TWO, &two)] {
            assert_eq!(starts(before), starts(after), "what they start changed");
            // The rest of the file: the options above, the empty line and
            // the end mark below.
            let head = |t: &str| t.split_once("start here").unwrap().0.to_string();
            assert_eq!(head(before), head(after));
            assert!(after.ends_with("\n\n# Gimbal OS boot entries end here"));
            assert_eq!(
                after.matches("\n\n").count(),
                before.matches("\n\n").count()
            );
        }
    }

    #[test]
    fn the_system_in_use_keeps_its_number_when_its_marked() {
        // Two entries start it, so the script leaves "Generation 92" out.
        assert!(THREE.contains("/Gimbal OS\ncomment: Gimbal OS Zokor"));
        let three = good(THREE);
        let want = [
            &TOP[..],
            &["/+Known good systems"],
            &EARLIER[1..3],
            &EARLIER[5..7],
            &GOOD_71,
            &EARLIER,
        ]
        .concat();
        assert_eq!(read(&three), want);
        assert_eq!(starts(THREE), starts(&three));
        // The same system under two numbers: the one in use.
        let mut gens = kept();
        gens.push(Generation {
            number: 95,
            ..gens[4].clone()
        });
        let again = rename(THREE, &gens, Some(95), &BTreeMap::new(), &date);
        assert!(again.contains("comment: System 95 in use · "), "{again}");
    }

    #[test]
    fn other_profiles_and_specialisations_are_kept() {
        let out = good(OTHER);
        let want = [
            &TOP[..],
            &[
                "/+Known good systems",
                "//+T1071 · Set up Docker",
                "///Default",
                "comment: Gimbal OS Zokor 26.11.20261223.a70507a (Linux 7.3.6), built on 2026-12-02 12:00:00",
                "///old-gpu",
                "comment: Gimbal OS Zokor 26.11.20261223.a70507a (Linux 7.3.6), built on 2026-12-02 12:00:00",
            ],
            &EARLIER,
            // Somebody's own profile: not Gimbal's to name.
            &[
                "/+Gimbal OS profile 'test'",
                "//Generation 1",
                "comment: Gimbal OS Zokor 26.11.20261223.a70507a (Linux 7.3.6), built on 2026-12-20 12:00:00",
            ],
        ]
        .concat();
        assert_eq!(read(&out), want);
        assert_eq!(starts(OTHER), starts(&out));
    }

    #[test]
    fn a_file_without_the_block_is_left_alone() {
        let text = "timeout: 5\n/Other\ncomment: Generation 3, x\n";
        assert_eq!(rename(text, &[], None, &BTreeMap::new(), &date), text);
    }
}
