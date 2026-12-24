// SPDX-License-Identifier: GPL-3.0-or-later
//! System updates (gimbal-manager-prompts/P5e-system-updates.md): reading
//! the installed flake's lock, the kernel guard, keeping the running kernel,
//! the prepared update's record, and when the weekly notification is due.
//! Shared by gimbald, `gimbal-client` and the Library tab. No I/O.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where the installed system follows Gimbal OS from (`inputs.gimbal`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// `github:OWNER/REPO/REF`.
    GitHub {
        owner: String,
        repo: String,
        r#ref: String,
    },
    /// `git+file:///…?ref=REF` and the like (the build VM's tests).
    Git { url: String, r#ref: String },
}

impl Origin {
    /// What `git ls-remote` asks, and for which ref.
    pub fn remote(&self) -> (String, String) {
        match self {
            Origin::GitHub { owner, repo, r#ref } => {
                (format!("https://github.com/{owner}/{repo}"), r#ref.clone())
            }
            Origin::Git { url, r#ref } => (url.clone(), r#ref.clone()),
        }
    }

    /// The flake reference for one exact commit (`--override-input`).
    pub fn at(&self, rev: &str) -> String {
        match self {
            Origin::GitHub { owner, repo, .. } => format!("github:{owner}/{repo}/{rev}"),
            Origin::Git { url, .. } => format!("git+{url}?rev={rev}"),
        }
    }
}

/// The installed lock's Gimbal OS and the nixpkgs it brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    pub rev: String,
    /// Unix seconds, when the lock has it.
    pub last_modified: Option<i64>,
    pub origin: Option<Origin>,
    /// The nixpkgs Gimbal OS's input pins: rev and narHash.
    pub nixpkgs: Option<(String, String)>,
}

impl Locked {
    pub fn short(&self) -> &str {
        self.rev.get(..7).unwrap_or(&self.rev)
    }
}

/// Reads `/etc/nixos/flake.lock`.
pub fn parse_lock(text: &str) -> Option<Locked> {
    let v: Value = serde_json::from_str(text).ok()?;
    let nodes = v.get("nodes")?;
    let root = v.get("root").and_then(Value::as_str).unwrap_or("root");
    let gimbal_name = nodes
        .pointer(&format!("/{root}/inputs/gimbal"))
        .and_then(Value::as_str)
        .unwrap_or("gimbal");
    let g = nodes.get(gimbal_name)?;
    let locked = g.get("locked")?;
    let s = |o: &Value, k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    let original = g.get("original");
    let origin = original.and_then(|o| match o.get("type").and_then(Value::as_str) {
        Some("github") => Some(Origin::GitHub {
            owner: s(o, "owner")?,
            repo: s(o, "repo")?,
            r#ref: s(o, "ref").unwrap_or_else(|| "HEAD".into()),
        }),
        Some("git") => Some(Origin::Git {
            url: s(o, "url")?,
            r#ref: s(o, "ref").unwrap_or_else(|| "HEAD".into()),
        }),
        _ => None,
    });
    let nixpkgs = g
        .pointer("/inputs/nixpkgs")
        .and_then(Value::as_str)
        .and_then(|n| nodes.get(n))
        .and_then(|n| n.get("locked"))
        .and_then(|l| Some((s(l, "rev")?, s(l, "narHash")?)));
    Some(Locked {
        rev: s(locked, "rev")?,
        last_modified: locked.get("lastModified").and_then(Value::as_i64),
        origin,
        nixpkgs,
    })
}

/// What a `nix build --dry-run` of the next system says (S3, M37).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DryRun {
    /// The kernel it would compile ([`kernel_to_build`]).
    pub kernel: Option<String>,
    /// Bytes to download from the caches, when Nix said.
    pub download: Option<u64>,
    /// Bytes the fetched paths take in the store once unpacked, when Nix
    /// said: what the update adds to the drive, besides what it builds.
    /// `Some(0)` when nothing is fetched.
    pub unpacked: Option<u64>,
}

/// Reads a dry run: the kernel guard's answer and the size of what it
/// fetches. Nix 2.35 prints "these 3 paths will be fetched (1.2 MiB
/// download, 5.9 MiB unpacked):" (sometimes "These", or "this path"); older
/// Nix printed "%.2f MiB" always. Several such lines add up. A fetch line
/// without sizes makes the size unknown.
pub fn read_dry_run(text: &str) -> DryRun {
    let mut download = 0u64;
    let mut unpacked = 0u64;
    let mut known = true;
    for line in text.lines() {
        if !line.to_ascii_lowercase().contains("will be fetched") {
            continue;
        }
        match fetch_sizes(line) {
            Some((d, u)) => {
                download = download.saturating_add(d);
                unpacked = unpacked.saturating_add(u);
            }
            None => known = false,
        }
    }
    DryRun {
        kernel: kernel_to_build(text),
        download: known.then_some(download),
        unpacked: known.then_some(unpacked),
    }
}

/// "(1.2 MiB download, 5.9 MiB unpacked)" in a fetch line, in bytes.
fn fetch_sizes(line: &str) -> Option<(u64, u64)> {
    let inside = line.split_once('(')?.1.split_once(')')?.0;
    let mut download = None;
    let mut unpacked = None;
    for part in inside.split(',') {
        let part = part.trim();
        if let Some(size) = part.strip_suffix("download") {
            download = parse_size(size);
        } else if let Some(size) = part.strip_suffix("unpacked") {
            unpacked = parse_size(size);
        }
    }
    Some((download?, unpacked?))
}

/// "1.7 GiB", "333.5 MiB", "0.5 KiB", "12 B" in bytes.
fn parse_size(text: &str) -> Option<u64> {
    let mut words = text.split_whitespace();
    let number: f64 = words.next()?.parse().ok()?;
    let unit = words.next()?;
    if words.next().is_some() || !number.is_finite() || number < 0.0 {
        return None;
    }
    let power = match unit {
        "B" | "bytes" => 0,
        "KiB" => 1,
        "MiB" => 2,
        "GiB" => 3,
        "TiB" => 4,
        "PiB" => 5,
        _ => return None,
    };
    Some((number * 1024f64.powi(power)).round() as u64)
}

/// 1 GiB in bytes.
pub const GIB: u64 = 1 << 30;

/// The room a new system needs on top of what it fetches (M37): the pieces
/// built here (its own small parts, imported apps rebuilt for the new
/// nixpkgs), which the dry run can't size, and the builds' temporary
/// files. At least [`SPACE_MARGIN_MIN`], or a [`SPACE_MARGIN_DIVISOR`]th of
/// the fetched size when that's more. On btrfs with compression the real
/// use is usually less than "unpacked", so this errs on the safe side.
pub const SPACE_MARGIN_MIN: u64 = 2 * GIB;
pub const SPACE_MARGIN_DIVISOR: u64 = 5;

/// The free space asked for when Nix didn't say how big the update is
/// (P5e's old fixed rule).
pub const SPACE_FALLBACK: u64 = 10_000_000_000;

/// The free space a new system needs in the store (M37): what it fetches,
/// unpacked, plus the margin. The old system stays until it's cleaned up,
/// so this is on top of everything already there.
pub fn space_needed(unpacked: Option<u64>) -> u64 {
    match unpacked {
        Some(u) => u.saturating_add(SPACE_MARGIN_MIN.max(u / SPACE_MARGIN_DIVISOR)),
        None => SPACE_FALLBACK,
    }
}

/// A prepare or update that stopped for lack of space, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    /// Free space the new system needs.
    pub need: u64,
    /// Free space there was.
    pub free: u64,
}

impl Space {
    /// Still short with `free_now` bytes free (as recorded, if unknown).
    pub fn short(&self, free_now: Option<u64>) -> bool {
        free_now.unwrap_or(self.free) < self.need
    }
}

/// Gimbal Manager offers "Free up space…" with any message that starts
/// with this (M37).
pub const SPACE_MESSAGE_START: &str = "Not enough free space";

/// Why the nightly prepare didn't build (M37).
pub fn space_prepare_message(s: Space) -> String {
    format!(
        "{SPACE_MESSAGE_START} to get the next Gimbal OS ready. It needs about {} free, and this computer has {}. Your current system stays until the new one is in place, so both need room.",
        crate::drives::size_label(s.need),
        crate::drives::size_label(s.free)
    )
}

/// Why "Update now" stopped before building (M37).
pub fn space_update_message(s: Space) -> String {
    format!(
        "{SPACE_MESSAGE_START} for this update. It needs about {} free, and this computer has {}. Nothing was changed. Free up space, then try again.",
        crate::drives::size_label(s.need),
        crate::drives::size_label(s.free)
    )
}

/// The weekly notification's body (S6, M37).
pub fn ready_body(system_needs_space: bool) -> &'static str {
    if system_needs_space {
        "Gimbal OS needs more free space first. Open Library to see how."
    } else {
        "Open Library to install them."
    }
}

/// The kernel a `nix build --dry-run` would compile (S3): a
/// `linux-VERSION.drv` in its "will be built" list. Headers, firmware and
/// modules packages aren't the kernel.
pub fn kernel_to_build(dry_run: &str) -> Option<String> {
    let mut building = false;
    for line in dry_run.lines() {
        let t = line.trim();
        let lower = t.to_ascii_lowercase();
        if lower.contains("will be built") {
            building = true;
            continue;
        }
        if lower.contains("will be fetched") || lower.contains("will be downloaded") {
            building = false;
            continue;
        }
        if !building {
            continue;
        }
        let Some(name) = t.rsplit('/').next() else {
            continue;
        };
        let Some(name) = name.strip_suffix(".drv") else {
            continue;
        };
        // "<hash>-linux-7.3.7"
        let Some((_, rest)) = name.split_once('-') else {
            continue;
        };
        if let Some(version) = rest.strip_prefix("linux-")
            && version.chars().next().is_some_and(|c| c.is_ascii_digit())
            && version
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c.is_ascii_alphabetic())
            && !version.contains("modules")
            && !version.contains("headers")
        {
            return Some(version.to_string());
        }
    }
    None
}

/// The running kernel's version from `uname -r` (`7.3.6`, never a local
/// suffix).
pub fn running_version(release: &str) -> String {
    release
        .trim()
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .to_string()
}

/// `kernel-skip.json` that keeps the running kernel from the nixpkgs the
/// system runs now and skips `new` (S3, kernel/packages.nix's format).
pub fn keep_kernel_json(new: &str, running: &str, nixpkgs_rev: &str, nar_hash: &str) -> String {
    let v = serde_json::json!({
        "skip": new,
        "keep": { "version": running, "rev": nixpkgs_rev, "narHash": nar_hash }
    });
    let mut s = serde_json::to_string_pretty(&v).expect("plain data");
    s.push('\n');
    s
}

/// The gist of a failed Nix command: the last `error:` with text after it
/// (Nix nests the cause last), with the lines that continue it, else the
/// last line. "no output" when there's nothing.
pub fn nix_error(output: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    let start = lines.iter().rposition(|l| {
        l.trim_start()
            .strip_prefix("error:")
            .is_some_and(|rest| !rest.trim().is_empty())
    });
    let Some(start) = start else {
        return lines
            .iter()
            .rfind(|l| !l.trim().is_empty())
            .map(|l| l.trim().to_string())
            .unwrap_or_else(|| "no output".into());
    };
    let mut parts = vec![
        lines[start]
            .trim_start()
            .trim_start_matches("error:")
            .trim()
            .to_string(),
    ];
    for l in lines.iter().skip(start + 1).take(3) {
        let t = l.trim();
        if t.is_empty() || t.starts_with('…') || t.starts_with("error:") {
            break;
        }
        parts.push(t.to_string());
    }
    let mut gist = parts.join(" ");
    if gist.chars().count() > 300 {
        gist = gist.chars().take(299).collect::<String>() + "…";
    }
    gist
}

/// The kernel guard's message (S3). Gimbal Manager shows the "Keep my
/// current kernel and update" button with any message that starts with
/// [`KERNEL_MESSAGE_START`].
pub fn kernel_message(new: &str, running: &str) -> String {
    // The same version built again (nixpkgs changed how it's built, or a
    // patch): "keep your current kernel (7.3.6)" beside "needs Linux 7.3.6"
    // would read as a contradiction (seen in the build VM, Dec 5).
    if new == running {
        format!(
            "{KERNEL_MESSAGE_START} a new build of Linux {new}, which isn't built yet. Building it here would take hours, so nothing was changed. Try again tomorrow, or keep the build you have for now."
        )
    } else {
        format!(
            "{KERNEL_MESSAGE_START} Linux {new}, which isn't built yet. Building it here would take hours, so nothing was changed. Try again tomorrow, or keep your current kernel ({running}) for now."
        )
    }
}

pub const KERNEL_MESSAGE_START: &str = "This update needs";

/// The nightly prepare's record (`/var/lib/gimbal/prepared/state.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prepared {
    /// The Gimbal OS commit it's for.
    #[serde(default)]
    pub rev: String,
    /// Unix seconds when it finished.
    #[serde(default)]
    pub time: i64,
    /// The new system built and is ready.
    #[serde(default)]
    pub ok: bool,
    /// A kernel the update would compile (never built).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel: Option<String>,
    /// Packages that didn't build (an imported app, by its derivation name).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
    /// Not built: too little free space (M37).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<Space>,
    /// In plain words.
    #[serde(default)]
    pub message: String,
    /// `.deb` and AppImage updates built into it (M40, D3 (a)): the next
    /// "Update now" installs them. With no newer Gimbal OS, `rev` is the
    /// installed one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<crate::auto_update::ReadyApp>,
    /// App updates left out because they didn't build (M40, D4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<crate::auto_update::LeftOut>,
    /// Most-up-to-date apps it holds back because their newer version
    /// didn't build (M41, decision 5): "Update now" starts from these.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub held: crate::versions::Held,
    /// Not built because the moment wasn't right (M38 U3): Library and the
    /// update icon say why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<Skipped>,
}

/// Why the nightly prepare didn't build at all (M38 U3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Skipped {
    /// The computer ran on its battery.
    Battery,
    /// The connection was metered.
    Metered,
    /// Anything else (tests; a newer gimbald's reason).
    #[serde(other)]
    Other,
}

impl Skipped {
    /// The prepare's own words for it ("Not now: on battery. …").
    pub fn reason(self) -> &'static str {
        match self {
            Skipped::Battery => "on battery",
            Skipped::Metered => "the connection is metered",
            Skipped::Other => "not now (test)",
        }
    }
}

/// "Not prepared last night: the computer was on battery. …" (M38 U3).
pub fn skipped_message(s: Skipped) -> String {
    let why = match s {
        Skipped::Battery => ": the computer was on battery",
        Skipped::Metered => ": the connection was metered",
        Skipped::Other => "",
    };
    format!("Not prepared last night{why}. It tries again tonight, or install it now.")
}

/// The derivations a build log says failed, by name: Nix 2.35's `error:
/// Cannot build '/nix/store/HASH-NAME.drv'.`, or `error: builder for '…'
/// failed …` before that. One that only needed a failed one (`Reason: 1
/// dependency failed.`) isn't listed.
pub fn failed_builds(log: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = log.lines().peekable();
    while let Some(line) = lines.next() {
        let rest = match line.split("Cannot build '").nth(1) {
            Some(rest) => {
                let dependent = lines.peek().is_some_and(|l| {
                    let l = l.trim();
                    l.starts_with("Reason:") && l.contains("dependenc")
                });
                (!dependent).then_some(rest)
            }
            None => line.split("builder for '").nth(1),
        };
        let Some(rest) = rest else {
            continue;
        };
        let Some(path) = rest.split('\'').next() else {
            continue;
        };
        let name = path
            .rsplit('/')
            .next()
            .unwrap_or("")
            .strip_suffix(".drv")
            .unwrap_or("");
        if let Some((_, n)) = name.split_once('-')
            && !n.is_empty()
            && !out.iter().any(|o: &String| o == n)
        {
            out.push(n.to_string());
        }
    }
    out
}

/// "the imported app Zoom" for a failed derivation name, when it's one of
/// the installed imports (`zoom-7.2.5.6661` for the `.deb` `zoom`).
pub fn failed_app<'a>(name: &str, imports: &'a [(String, String)]) -> Option<&'a str> {
    imports
        .iter()
        .find(|(id, _)| name == id || name.starts_with(&format!("{id}-")))
        .map(|(_, shown)| shown.as_str())
}

/// When the weekly notification goes out (S6): once a week, from Saturday
/// 06:00. `saturday_6am` is the latest Saturday 06:00 at or before `now`.
/// At 06:00–06:59 it's sent as is (the user is asleep; it waits on screen);
/// later, only while the session is active.
pub fn notify_due(
    now: i64,
    saturday_6am: i64,
    last_notified: i64,
    waiting: bool,
    active: bool,
) -> bool {
    waiting
        && now >= saturday_6am
        && last_notified < saturday_6am
        && (now < saturday_6am + 3600 || active)
}

/// "Updates are ready: Gimbal OS, 2 apps and firmware for 1 device."
/// `firmware` counts devices with a firmware update (M15 AF4).
pub fn ready_text(system: bool, apps: usize, firmware: usize) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if system {
        parts.push("Gimbal OS".into());
    }
    match apps {
        0 => {}
        1 => parts.push("1 app".into()),
        n => parts.push(format!("{n} apps")),
    }
    if let Some(f) = crate::firmware::count_words(firmware) {
        parts.push(f);
    }
    let list = match parts.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    Some(format!("Updates are ready: {list}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skipped_prepare_says_why() {
        assert_eq!(
            skipped_message(Skipped::Battery),
            "Not prepared last night: the computer was on battery. It tries again tonight, or install it now."
        );
        assert_eq!(
            skipped_message(Skipped::Metered),
            "Not prepared last night: the connection was metered. It tries again tonight, or install it now."
        );
        assert_eq!(
            skipped_message(Skipped::Other),
            "Not prepared last night. It tries again tonight, or install it now."
        );
        // Recorded in state.json; an unknown reason still reads.
        let p: Prepared = serde_json::from_str(r#"{"rev":"abc1234","skipped":"metered"}"#).unwrap();
        assert_eq!(p.skipped, Some(Skipped::Metered));
        let p: Prepared =
            serde_json::from_str(r#"{"rev":"abc1234","skipped":"solar-flare"}"#).unwrap();
        assert_eq!(p.skipped, Some(Skipped::Other));
        let text = serde_json::to_string(&Prepared {
            skipped: Some(Skipped::Battery),
            ..Default::default()
        })
        .unwrap();
        assert!(text.contains(r#""skipped":"battery""#), "{text}");
        assert!(
            !serde_json::to_string(&Prepared::default())
                .unwrap()
                .contains("skipped")
        );
    }

    #[test]
    fn the_kernel_message_names_both_versions_or_a_new_build() {
        assert_eq!(
            kernel_message("7.4.2", "7.3.6"),
            "This update needs Linux 7.4.2, which isn't built yet. Building it here would take hours, so nothing was changed. Try again tomorrow, or keep your current kernel (7.3.6) for now."
        );
        assert_eq!(
            kernel_message("7.3.6", "7.3.6"),
            "This update needs a new build of Linux 7.3.6, which isn't built yet. Building it here would take hours, so nothing was changed. Try again tomorrow, or keep the build you have for now."
        );
        assert!(kernel_message("7.3.6", "7.3.6").starts_with(KERNEL_MESSAGE_START));
    }

    /// An evaluation error as Nix 2.3x prints it (the build VM, Dec 5,
    /// a misspelt kernel option; trimmed).
    #[test]
    fn a_nix_error_reads_as_its_cause() {
        let out = "warning: updating lock file\nerror:
       … while calling the 'head' builtin
         at /nix/store/x-source/lib/attrsets.nix:1696:13:
       … while evaluating the attribute 'value'

       error: The option `boot.kernelPatches.\"[definition 1-entry 1]\".extraStructuredConfig' does not exist. Definition values:
       - In `/nix/store/y-source/laptop-apps.nix': { EXPERT = ...; }
       Did you mean `boot.kernelPatches.\"[definition 1-entry 1]\".structuredExtraConfig' instead?
";
        assert_eq!(
            nix_error(out),
            "The option `boot.kernelPatches.\"[definition 1-entry 1]\".extraStructuredConfig' does not exist. Definition values: - In `/nix/store/y-source/laptop-apps.nix': { EXPERT = ...; } Did you mean `boot.kernelPatches.\"[definition 1-entry 1]\".structuredExtraConfig' instead?"
        );
        assert_eq!(nix_error("one\nlast line\n\n"), "last line");
        assert_eq!(nix_error(""), "no output");
    }

    /// The shape of an installed machine's lock (the laptop's, Dec 3,
    /// trimmed).
    const LOCK: &str = r#"{
      "nodes": {
        "gimbal": {
          "inputs": { "nixpkgs": "nixpkgs", "home-manager": "home-manager" },
          "locked": { "lastModified": 1796417288, "narHash": "sha256-x", "owner": "Kcanady21", "repo": "gimbal-nix", "rev": "40e3af9aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "type": "github" },
          "original": { "owner": "Kcanady21", "ref": "stable", "repo": "gimbal-nix", "type": "github" }
        },
        "nixpkgs": {
          "locked": { "lastModified": 1795832974, "narHash": "sha256-XN5NAtLERsuB/F5DWyeUxpxILlFEHbNSUaBYOIzRJp4=", "owner": "NixOS", "repo": "nixpkgs", "rev": "8ce6465c7afa9179ae4f6d785e1f06dc1a5a6862", "type": "github" }
        },
        "root": { "inputs": { "gimbal": "gimbal" } }
      },
      "root": "root", "version": 7
    }"#;

    #[test]
    fn the_installed_lock() {
        let l = parse_lock(LOCK).unwrap();
        assert_eq!(l.short(), "40e3af9");
        assert_eq!(l.last_modified, Some(1796417288));
        let o = l.origin.clone().unwrap();
        assert_eq!(
            o.remote(),
            (
                "https://github.com/Kcanady21/gimbal-nix".into(),
                "stable".into()
            )
        );
        assert_eq!(o.at("abc"), "github:Kcanady21/gimbal-nix/abc");
        assert_eq!(
            l.nixpkgs,
            Some((
                "8ce6465c7afa9179ae4f6d785e1f06dc1a5a6862".into(),
                "sha256-XN5NAtLERsuB/F5DWyeUxpxILlFEHbNSUaBYOIzRJp4=".into()
            ))
        );
        let git = Origin::Git {
            url: "file:///root/gimbal".into(),
            r#ref: "stable".into(),
        };
        assert_eq!(git.at("abc"), "git+file:///root/gimbal?rev=abc");
        assert!(parse_lock("{}").is_none());
    }

    #[test]
    fn the_kernel_guard_reads_the_dry_run() {
        let dry = "these 3 derivations will be built:\n  /nix/store/aaaa-linux-7.3.7.drv\n  /nix/store/bbbb-linux-7.3.7-modules.drv\n  /nix/store/cccc-nixos-system-gimbal.drv\nthese 12 paths will be fetched (40 MiB download, 200 MiB unpacked):\n  /nix/store/dddd-linux-7.3.6\n";
        assert_eq!(kernel_to_build(dry), Some("7.3.7".into()));
        let no = "these 2 derivations will be built:\n  /nix/store/eeee-linux-headers-7.3.drv\n  /nix/store/ffff-zoom-7.2.5.drv\nthese 1 paths will be fetched:\n  /nix/store/gggg-linux-7.3.7\n";
        assert_eq!(kernel_to_build(no), None, "fetched from the cache is fine");
        assert_eq!(kernel_to_build(""), None);
        assert_eq!(running_version("7.3.6\n"), "7.3.6");
        assert_eq!(running_version("7.3.6-gimbal"), "7.3.6");
        let json = keep_kernel_json("7.3.7", "7.3.6", "8ce6465", "sha256-x");
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["skip"], "7.3.7");
        assert_eq!(v["keep"]["version"], "7.3.6");
        assert_eq!(v["keep"]["rev"], "8ce6465");
    }

    #[test]
    fn the_dry_run_says_how_big_the_update_is() {
        // Real Nix 2.35.6 output on Kyle's desktop (Dec 10): the system
        // against stable (everything already here, three small builds) …
        let system = read_dry_run(include_str!("../tests/fixtures/dry-run-system.txt"));
        assert_eq!(system.kernel, None);
        assert_eq!(system.unpacked, Some(0), "nothing fetched");
        assert_eq!(space_needed(system.unpacked), SPACE_MARGIN_MIN);
        // … 107 paths: "775.1 MiB download, 3.2 GiB unpacked" …
        let fetch = read_dry_run(include_str!("../tests/fixtures/dry-run-fetch.txt"));
        assert_eq!(
            fetch.download,
            Some((775.1 * 1024.0 * 1024.0f64).round() as u64)
        );
        assert_eq!(fetch.unpacked, Some((3.2 * GIB as f64).round() as u64));
        // … and one path ("this path will be fetched").
        let one = read_dry_run(include_str!("../tests/fixtures/dry-run-one.txt"));
        assert_eq!(
            one.unpacked,
            Some((5.9 * 1024.0 * 1024.0f64).round() as u64)
        );
        // Capitalised, older Nix's two decimals, KiB, and two lines added up.
        let two = "These 3 paths will be fetched (1.2 MiB download, 5.9 MiB unpacked):\n  /nix/store/a\nthese 2 paths will be fetched (0.50 KiB download, 1.00 GiB unpacked):\n  /nix/store/b\n";
        let two = read_dry_run(two);
        assert_eq!(
            two.unpacked,
            Some((5.9 * 1048576.0f64).round() as u64 + GIB)
        );
        assert_eq!(
            two.download,
            Some((1.2 * 1048576.0f64).round() as u64 + 512)
        );
        // No sizes on a fetch line: unknown, so the old 10 GB applies.
        let unknown = read_dry_run("these 1 paths will be fetched:\n  /nix/store/c\n");
        assert_eq!(unknown.unpacked, None);
        assert_eq!(space_needed(unknown.unpacked), SPACE_FALLBACK);
        let odd = read_dry_run("these 1 paths will be fetched (lots download, more unpacked):\n");
        assert_eq!(odd.unpacked, None);
        // The kernel is still found from the same output.
        let kernel = read_dry_run(
            "these 2 derivations will be built:\n  /nix/store/kkkk-linux-7.3.7.drv\n  /nix/store/ssss-nixos-system.drv\nthese 40 paths will be fetched (1.0 GiB download, 4.0 GiB unpacked):\n  /nix/store/dddd-linux-7.3.6\n",
        );
        assert_eq!(kernel.kernel.as_deref(), Some("7.3.7"));
        assert_eq!(kernel.unpacked, Some(4 * GIB));
        assert_eq!(
            read_dry_run(""),
            DryRun {
                kernel: None,
                download: Some(0),
                unpacked: Some(0)
            }
        );
    }

    #[test]
    fn the_space_rule_adds_a_margin_to_what_is_fetched() {
        let gib = |g: f64| (g * GIB as f64).round() as u64;
        assert_eq!(space_needed(Some(0)), 2 * GIB);
        assert_eq!(space_needed(Some(GIB)), 3 * GIB);
        // A fresh install's system (Dec 10): 8.9 GiB, a fifth is less than 2.
        assert_eq!(space_needed(Some(gib(8.9))), gib(8.9) + 2 * GIB);
        // Kyle's two-week catch-up: 12.9 GiB + a fifth = about 15.5 GiB.
        let need = space_needed(Some(gib(12.9)));
        assert_eq!(need, gib(12.9) + gib(12.9) / 5);
        assert_eq!(crate::drives::size_label(need), "17 GB");
        assert_eq!(space_needed(None), SPACE_FALLBACK);
        assert_eq!(space_needed(Some(u64::MAX)), u64::MAX);
    }

    #[test]
    fn short_of_space_is_said_in_plain_words() {
        let s = Space {
            need: 16_600_000_000,
            free: 11_200_000_000,
        };
        assert_eq!(
            space_prepare_message(s),
            "Not enough free space to get the next Gimbal OS ready. It needs about 17 GB free, and this computer has 11 GB. Your current system stays until the new one is in place, so both need room."
        );
        let u = space_update_message(Space {
            need: 9_800_000_000,
            free: 4_500_000_000,
        });
        assert_eq!(
            u,
            "Not enough free space for this update. It needs about 9.8 GB free, and this computer has 4.5 GB. Nothing was changed. Free up space, then try again."
        );
        assert!(u.starts_with(SPACE_MESSAGE_START));
        assert!(s.short(None));
        assert!(s.short(Some(16_000_000_000)));
        assert!(!s.short(Some(20_000_000_000)), "freed enough since");
        // A record from before M37 still reads.
        let old: Prepared =
            serde_json::from_str(r#"{"rev":"abc","time":1,"ok":false,"message":"x"}"#).unwrap();
        assert_eq!(old.space, None);
        let new = Prepared {
            rev: "abc".into(),
            space: Some(s),
            ..Prepared::default()
        };
        let back: Prepared = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(back.space, Some(s));
        assert_eq!(ready_body(false), "Open Library to install them.");
        assert_eq!(
            ready_body(true),
            "Gimbal OS needs more free space first. Open Library to see how."
        );
    }

    const NIX_2_35: &str =
        "building '/nix/store/yqzvykx3d5wyn4wbb32ddbhygcl468m5-pengvin-rust.drv'...
error: Cannot build '/nix/store/yqzvykx3d5wyn4wbb32ddbhygcl468m5-pengvin-rust.drv'.
       Reason: builder failed with exit code 101.
       Output paths:
         /nix/store/qhgby4xyn28pfwbnsvnb5b0wvlxjg0cv-pengvin-rust
       Last 1 log lines:
       > hi
       For full logs, run:
         nix log /nix/store/yqzvykx3d5wyn4wbb32ddbhygcl468m5-pengvin-rust.drv
error: Cannot build '/nix/store/8z8xczd5dmkmwwvnrldv0hcqc6q47slf-pengvin-0.3.1-room.drv'.
       Reason: 1 dependency failed.
       Output paths:
         /nix/store/flkwdyiffi8604ahxibgw5dn05glrbyr-pengvin-0.3.1-room
error: Cannot build '/nix/store/d874yh6y202100pb0xc5b8baf96bmgdy-nixos-system-gimbal.drv'.
       Reason: 1 dependency failed.";

    #[test]
    fn failed_imports_are_named() {
        let log = "error: builder for '/nix/store/abcd-zoom-7.2.5.6661.drv' failed with exit code 1;\n       last 10 log lines:\nerror: 1 dependencies of derivation '/nix/store/x-nixos-system.drv' failed to build\nerror: builder for '/nix/store/abcd-zoom-7.2.5.6661.drv' failed";
        assert_eq!(failed_builds(log), ["zoom-7.2.5.6661"]);
        // Nix 2.35.6's words (a real run): the failed one, not what needed it.
        assert_eq!(failed_builds(NIX_2_35), ["pengvin-rust"]);
        let imports = vec![("zoom".to_string(), "Zoom".to_string())];
        assert_eq!(failed_app("zoom-7.2.5.6661", &imports), Some("Zoom"));
        assert_eq!(failed_app("zoomer-1", &imports), None);
    }

    #[test]
    fn the_weekly_notification_waits_for_saturday_and_comes_once() {
        let sat6 = 1_000_000;
        // Saturday 06:20, asleep: sent.
        assert!(notify_due(sat6 + 1200, sat6, 0, true, false));
        // Friday: not yet.
        assert!(!notify_due(sat6 - 3600, sat6, 0, true, true));
        // Already sent this week.
        assert!(!notify_due(sat6 + 1200, sat6, sat6 + 60, true, true));
        // Missed (computer off at 06:00): the first active hour after.
        assert!(!notify_due(sat6 + 5 * 3600, sat6, 0, true, false));
        assert!(notify_due(sat6 + 5 * 3600, sat6, 0, true, true));
        // Nothing waiting: never.
        assert!(!notify_due(sat6 + 60, sat6, 0, false, true));
        assert_eq!(
            ready_text(true, 2, 0).as_deref(),
            Some("Updates are ready: Gimbal OS and 2 apps.")
        );
        assert_eq!(
            ready_text(false, 1, 0).as_deref(),
            Some("Updates are ready: 1 app.")
        );
        assert_eq!(ready_text(false, 0, 0), None);
        assert_eq!(
            ready_text(true, 2, 1).as_deref(),
            Some("Updates are ready: Gimbal OS, 2 apps and firmware for 1 device.")
        );
        assert_eq!(
            ready_text(false, 0, 2).as_deref(),
            Some("Updates are ready: firmware for 2 devices.")
        );
    }
}
