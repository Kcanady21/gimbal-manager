// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8d (AI-D23): what Gimbal's assistant may read and change, without the
//! director. `~/.config/gimbal-ai/assistant.json` (schema 1, under an
//! `flock` like `tools.json`): the "read all my files" switch, folders
//! allowed ahead of time or answered Always / Never, and the person's own
//! never-read list. Gimbal Manager writes it; the director writes it only
//! for an approval's Always or Never. The assistant itself can't: its file
//! tools never write Gimbal's own folders.
//!
//! The guard is here too, as plain functions on paths: what's never
//! readable (AI8b's secrets list and more), what's never writable, and the
//! read and write gates. The director's file tools call them on every call.
//! The diff the approval shows is here as well.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dirs::Dirs;

pub const SCHEMA: u32 = 1;

/// A folder's answer: read only, read and change, or never change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    pub access: Access,
}

/// `assistant.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    #[serde(default = "schema")]
    pub schema: u32,
    /// "Let the assistant read all my files": off unless the person said so.
    #[serde(default)]
    pub read_all: bool,
    #[serde(default)]
    pub folders: Vec<Folder>,
    /// "Never let it read…": the person's own additions to the secrets list.
    #[serde(default)]
    pub never_read: Vec<PathBuf>,
}

fn schema() -> u32 {
    SCHEMA
}

impl Default for Files {
    fn default() -> Self {
        Files {
            schema: SCHEMA,
            read_all: false,
            folders: Vec::new(),
            never_read: Vec::new(),
        }
    }
}

fn lock_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

impl Files {
    /// Missing, unreadable or newer than this build: no access at all.
    pub fn load(path: &Path) -> Files {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Files>(&t).ok())
            .filter(|f| f.schema <= SCHEMA)
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut f = self.clone();
        f.schema = SCHEMA;
        let text = serde_json::to_string_pretty(&f).map_err(std::io::Error::other)?;
        crate::dirs::write_whole(path, &(text + "\n"))
    }

    /// Reads, changes and writes under `assistant.json.lock`.
    pub fn update<R>(
        path: &Path,
        change: impl FnOnce(&mut Files) -> R,
    ) -> std::io::Result<(Files, R)> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path(path))?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)?;
        let mut f = Files::load(path);
        let r = change(&mut f);
        let saved = f.save(path);
        let _ = rustix::fs::flock(&lock, rustix::fs::FlockOperation::Unlock);
        saved.map(|()| (f, r))
    }

    /// The folder entry that covers `path`: the longest one it's inside.
    pub fn folder_for(&self, path: &Path) -> Option<&Folder> {
        self.folders
            .iter()
            .filter(|f| path.starts_with(&f.path))
            .max_by_key(|f| f.path.components().count())
    }

    /// Sets a folder's answer, replacing any entry for the same folder.
    pub fn set_folder(&mut self, path: &Path, access: Access) {
        self.folders.retain(|f| f.path != path);
        self.folders.push(Folder {
            path: path.to_path_buf(),
            access,
        });
        self.folders.sort_by(|a, b| a.path.cmp(&b.path));
    }

    pub fn remove_folder(&mut self, path: &Path) {
        self.folders.retain(|f| f.path != path);
    }

    /// Whether the file tools are offered at all: the switch, or at least
    /// one folder it may read.
    pub fn any_access(&self) -> bool {
        self.read_all
            || self
                .folders
                .iter()
                .any(|f| matches!(f.access, Access::Read | Access::Write))
    }
}

/// Why a file tool said no. Each has its plain words (`message`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// On the secrets list (or the person's never-read list).
    Secret,
    /// Gimbal's own AI settings and log.
    NeverWrite,
    /// Neither read-all nor an allowed folder.
    NoAccess,
    /// The folder was answered Never.
    Never,
    /// The person answered Not now.
    NotNow,
    /// A file the person can't change (`/etc`, the Nix store…).
    System,
    /// The person's own file permissions say no.
    Permission,
}

impl Refusal {
    pub fn id(self) -> &'static str {
        match self {
            Refusal::Secret => "secret",
            Refusal::NeverWrite => "never-write",
            Refusal::NoAccess => "no-access",
            Refusal::Never => "never",
            Refusal::NotNow => "not-now",
            Refusal::System => "system",
            Refusal::Permission => "permission",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Refusal::Secret => {
                "This file is on the list the assistant may never read (keys, passwords, sign-ins and the like)."
            }
            Refusal::NeverWrite => {
                "These are Gimbal's own assistant settings and log. The assistant can't change them."
            }
            Refusal::NoAccess => {
                "The assistant hasn't been given this folder. The person can allow it in Settings → AI & Agents → Assistant → Files."
            }
            Refusal::Never => {
                "The person said the assistant may never change files in this folder."
            }
            Refusal::NotNow => "The person said no to this change for now.",
            Refusal::System => {
                "This is a system file. On Gimbal OS it changes through Gimbal Manager's Settings or `gimbal apply`, not by editing it. Tell the person where to make the change instead."
            }
            Refusal::Permission => {
                "The person's own account can't change this file, so the assistant can't either."
            }
        }
    }
}

/// Makes a path the tools were given absolute: `~` and relative paths are
/// the home folder's; `.` and `..` are taken out. Symlinks are followed by
/// `resolve`.
pub fn absolute(home: &Path, given: &str) -> PathBuf {
    let given = given.trim();
    let raw = if given == "~" {
        home.to_path_buf()
    } else if let Some(rest) = given.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(given).is_absolute() {
        PathBuf::from(given)
    } else {
        home.join(given)
    };
    let mut out = PathBuf::from("/");
    for c in raw.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

/// The real path, symlinks followed. A file that doesn't exist yet (a
/// write) is its real folder plus its name.
pub fn resolve(home: &Path, given: &str) -> Result<PathBuf, String> {
    let abs = absolute(home, given);
    if let Ok(p) = std::fs::canonicalize(&abs) {
        return Ok(p);
    }
    let name = abs
        .file_name()
        .ok_or_else(|| "That isn't a file's path.".to_string())?;
    let parent = abs.parent().unwrap_or(Path::new("/"));
    let real = std::fs::canonicalize(parent)
        .map_err(|_| format!("There's no folder {}.", parent.display()))?;
    Ok(real.join(name))
}

fn home_forms(home: &Path) -> Vec<PathBuf> {
    let mut v = vec![home.to_path_buf()];
    if let Ok(c) = std::fs::canonicalize(home)
        && c != home
    {
        v.push(c);
    }
    v
}

/// Folders and files under the home folder that are never read, beyond
/// AI8b's sandbox list (AI8d decision 5).
const MORE_SECRETS: &[&str] = &[
    ".password-store",
    ".config/Bitwarden",
    ".config/1Password",
    ".var/app/com.bitwarden.desktop",
    ".local/share/KeePassXC",
];

/// Never readable, switch or not (AI-D23): AI8b's secrets list, `.env`
/// files anywhere, password-manager data, the kernel's and the session's
/// own folders, and the person's never-read list.
pub fn never_readable(home: &Path, files: &Files, path: &Path) -> bool {
    for h in home_forms(home) {
        for (p, _) in crate::secrets::paths(&h) {
            if path.starts_with(&p) {
                return true;
            }
        }
        for rel in MORE_SECRETS {
            if path.starts_with(h.join(rel)) {
                return true;
            }
        }
    }
    for c in path.components() {
        if let Component::Normal(n) = c {
            let n = n.to_string_lossy();
            if n == ".env" || n.starts_with(".env.") {
                return true;
            }
        }
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("kdbx"))
    {
        return true;
    }
    for sys in ["/proc", "/sys", "/dev"] {
        if path.starts_with(sys) {
            return true;
        }
    }
    if path.starts_with("/run") && !path.starts_with("/run/media") {
        return true;
    }
    files.never_read.iter().any(|n| path.starts_with(n))
}

/// Never written, even when readable: Gimbal's own AI switch, these
/// settings, the director's data and its log. The assistant can't give
/// itself access or wipe its tracks.
pub fn never_writable(dirs: &Dirs, path: &Path) -> bool {
    [
        dirs.config_home.join("gimbal"),
        dirs.config_home.join("gimbal-ai"),
        dirs.data_home.join("gimbal-ai"),
        dirs.state_home.join("gimbal-ai"),
    ]
    .iter()
    .any(|p| path.starts_with(p))
}

/// Folders a person can't write on Gimbal OS: the answer points at Gimbal's
/// own pages.
pub fn is_system_path(path: &Path) -> bool {
    [
        "/etc", "/nix", "/usr", "/boot", "/var", "/opt", "/srv", "/root",
    ]
    .iter()
    .any(|p| path.starts_with(p))
}

/// The read gate (decision 5, steps 3 and 5).
pub fn may_read(home: &Path, files: &Files, path: &Path) -> Result<(), Refusal> {
    if never_readable(home, files, path) {
        return Err(Refusal::Secret);
    }
    if files.read_all {
        return Ok(());
    }
    match files.folder_for(path).map(|f| f.access) {
        Some(Access::Read | Access::Write) => Ok(()),
        _ => Err(Refusal::NoAccess),
    }
}

/// What a write needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteGate {
    /// Allowed ahead of time or answered Always: no question.
    Allowed,
    /// Asked, for this folder.
    Ask,
    Refused(Refusal),
}

/// The write gate (decision 5, steps 3, 4 and 6). The person's own
/// permissions (step 7) are `writable`'s, checked after.
pub fn write_gate(dirs: &Dirs, files: &Files, path: &Path) -> WriteGate {
    if never_readable(&dirs.home, files, path) {
        return WriteGate::Refused(Refusal::Secret);
    }
    if never_writable(dirs, path) {
        return WriteGate::Refused(Refusal::NeverWrite);
    }
    match files.folder_for(path).map(|f| f.access) {
        Some(Access::Write) => WriteGate::Allowed,
        Some(Access::Never) => WriteGate::Refused(Refusal::Never),
        _ => WriteGate::Ask,
    }
}

/// Whether the person's own account may write `path` (or create it in its
/// folder).
pub fn writable(path: &Path) -> bool {
    let target = if path.exists() {
        path.to_path_buf()
    } else {
        match path.parent() {
            Some(p) => p.to_path_buf(),
            None => return false,
        }
    };
    rustix::fs::access(&target, rustix::fs::Access::WRITE_OK).is_ok()
}

/// Step 7: a write the account can't make, in words. `None`: it can.
pub fn permission_refusal(path: &Path) -> Option<Refusal> {
    if writable(path) {
        None
    } else if is_system_path(path) {
        Some(Refusal::System)
    } else {
        Some(Refusal::Permission)
    }
}

// --------------------------------------------------------------- the diff

/// A unified diff of `old` → `new` for the approval card: three lines of
/// context, `---`/`+++` with the path. The common start and end are taken
/// off first, so a small change in a big file stays cheap; a middle too
/// big to compare line by line shows as removed and added whole.
pub fn unified_diff(path: &Path, old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let shown = path.display();
    let mut out = format!("--- {shown}\n+++ {shown}\n");
    if a == b {
        if old != new {
            out.push_str("(Only the line endings change.)\n");
        }
        return out;
    }
    let mut start = 0;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    let mut end_a = a.len();
    let mut end_b = b.len();
    while end_a > start && end_b > start && a[end_a - 1] == b[end_b - 1] {
        end_a -= 1;
        end_b -= 1;
    }
    // The middle, as (tag, line): ' ' same, '-' removed, '+' added.
    let mid_a = &a[start..end_a];
    let mid_b = &b[start..end_b];
    let mut ops: Vec<(char, &str)> = Vec::new();
    if mid_a.len().saturating_mul(mid_b.len()) <= 4_000_000 {
        let (n, m) = (mid_a.len(), mid_b.len());
        // Longest common subsequence, from the end.
        let mut lcs = vec![0u32; (n + 1) * (m + 1)];
        let at = |i: usize, j: usize| i * (m + 1) + j;
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[at(i, j)] = if mid_a[i] == mid_b[j] {
                    lcs[at(i + 1, j + 1)] + 1
                } else {
                    lcs[at(i + 1, j)].max(lcs[at(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && mid_a[i] == mid_b[j] {
                ops.push((' ', mid_a[i]));
                i += 1;
                j += 1;
            } else if i < n && (j == m || lcs[at(i + 1, j)] >= lcs[at(i, j + 1)]) {
                // Removed lines before added ones, as diff shows them.
                ops.push(('-', mid_a[i]));
                i += 1;
            } else {
                ops.push(('+', mid_b[j]));
                j += 1;
            }
        }
    } else {
        ops.extend(mid_a.iter().map(|l| ('-', *l)));
        ops.extend(mid_b.iter().map(|l| ('+', *l)));
    }
    // Three lines of context around the middle (one hunk: the middle is
    // already the only part that differs).
    let ctx_before = start.saturating_sub(3);
    let after = 3.min(a.len() - end_a);
    let a_count = (start - ctx_before) + ops.iter().filter(|o| o.0 != '+').count() + after;
    let b_count = (start - ctx_before) + ops.iter().filter(|o| o.0 != '-').count() + after;
    out.push_str(&format!(
        "@@ -{},{} +{},{} @@\n",
        if a_count == 0 {
            ctx_before
        } else {
            ctx_before + 1
        },
        a_count,
        if b_count == 0 {
            ctx_before
        } else {
            ctx_before + 1
        },
        b_count
    ));
    for l in &a[ctx_before..start] {
        out.push_str(&format!(" {l}\n"));
    }
    for (tag, l) in ops {
        out.push_str(&format!("{tag}{l}\n"));
    }
    for l in &a[end_a..end_a + after] {
        out.push_str(&format!(" {l}\n"));
    }
    out
}

/// Whether bytes look like text: no NUL in the first 8 KiB.
pub fn looks_like_text(bytes: &[u8]) -> bool {
    !bytes.iter().take(8192).any(|b| *b == 0)
}

/// A short name for a file's kind, for a refused binary read.
pub fn kind_of(path: &Path, bytes: &[u8]) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "heic" | "avif" => "a picture",
        "mp3" | "flac" | "ogg" | "wav" | "opus" | "m4a" => "a sound file",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "a video",
        "pdf" => "a PDF",
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "bz2" => "an archive",
        "gguf" | "safetensors" | "bin" => "a data file",
        _ if bytes.starts_with(b"\x7fELF") => "a program",
        _ => "not a text file",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("gimbal-ai8d-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn it_saves_and_reads_back_and_a_newer_file_gives_no_access() {
        let root = scratch("files");
        let path = root.join("assistant.json");
        let (f, ()) = Files::update(&path, |f| {
            f.read_all = true;
            f.set_folder(Path::new("/home/p/Notes"), Access::Read);
            f.set_folder(Path::new("/home/p/.config/mango"), Access::Write);
            f.set_folder(Path::new("/home/p/Notes"), Access::Write);
            f.never_read.push("/home/p/Private".into());
        })
        .unwrap();
        assert_eq!(f.folders.len(), 2, "one entry per folder");
        assert_eq!(Files::load(&path), f);
        std::fs::write(&path, r#"{"schema": 9, "read_all": true}"#).unwrap();
        assert_eq!(Files::load(&path), Files::default());
        assert!(!Files::default().any_access());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn paths_are_made_absolute_in_the_home_folder() {
        let h = Path::new("/home/p");
        assert_eq!(absolute(h, "~/.config/x"), Path::new("/home/p/.config/x"));
        assert_eq!(absolute(h, "Notes/a.md"), Path::new("/home/p/Notes/a.md"));
        assert_eq!(absolute(h, "~"), Path::new("/home/p"));
        assert_eq!(
            absolute(h, "/home/p/Notes/../.ssh/id"),
            Path::new("/home/p/.ssh/id")
        );
        assert_eq!(absolute(h, "/../../etc/passwd"), Path::new("/etc/passwd"));
    }

    #[test]
    fn the_secrets_are_never_readable_switch_or_not() {
        let h = Path::new("/home/p");
        let mut f = Files {
            read_all: true,
            ..Files::default()
        };
        f.never_read.push("/home/p/Private".into());
        for secret in [
            "/home/p/.ssh/id_test",
            "/home/p/.gnupg/x",
            "/home/p/.local/share/keyrings/login.keyring",
            "/home/p/.mozilla/firefox/x/logins.json",
            "/home/p/.config/gh/hosts.yml",
            "/home/p/.claude.json",
            "/home/p/.config/gimbal-ai/tools.json",
            "/home/p/.config/gimbal-ai/tools/camofox/access-key",
            "/home/p/Projects/app/.env",
            "/home/p/Projects/app/.env.local",
            "/home/p/Projects/app/.env/thing",
            "/home/p/Passwords.kdbx",
            "/home/p/.password-store/x.gpg",
            "/home/p/.config/Bitwarden/data.json",
            "/proc/self/environ",
            "/sys/kernel",
            "/dev/sda",
            "/run/user/1000/gimbal-ai/control.sock",
            "/home/p/Private/diary.txt",
        ] {
            assert!(never_readable(h, &f, Path::new(secret)), "{secret}");
            assert_eq!(
                may_read(h, &f, Path::new(secret)),
                Err(Refusal::Secret),
                "{secret}"
            );
        }
        for fine in [
            "/home/p/.config/mango/config.conf",
            "/etc/nixos/configuration.nix",
            "/run/media/p/Drive/notes.txt",
            "/home/p/.envoy/config",
            "/home/p/Projects/app/env.example",
        ] {
            assert!(!never_readable(h, &f, Path::new(fine)), "{fine}");
            assert_eq!(may_read(h, &f, Path::new(fine)), Ok(()), "{fine}");
        }
    }

    #[test]
    fn reading_needs_the_switch_or_a_folder() {
        let h = Path::new("/home/p");
        let mut f = Files::default();
        assert_eq!(
            may_read(h, &f, Path::new("/home/p/Notes/a.md")),
            Err(Refusal::NoAccess)
        );
        f.set_folder(Path::new("/home/p/Notes"), Access::Read);
        f.set_folder(Path::new("/home/p/Code"), Access::Write);
        f.set_folder(Path::new("/home/p/Music"), Access::Never);
        assert!(f.any_access());
        assert_eq!(may_read(h, &f, Path::new("/home/p/Notes/a.md")), Ok(()));
        assert_eq!(may_read(h, &f, Path::new("/home/p/Code/x.rs")), Ok(()));
        assert_eq!(
            may_read(h, &f, Path::new("/home/p/Music/a.flac")),
            Err(Refusal::NoAccess)
        );
        assert_eq!(
            may_read(h, &f, Path::new("/home/p/Notesy/a.md")),
            Err(Refusal::NoAccess),
            "a folder's name isn't a prefix of another's"
        );
        let mut never_only = Files::default();
        never_only.set_folder(Path::new("/home/p/Music"), Access::Never);
        assert!(!never_only.any_access());
    }

    #[test]
    fn writing_is_asked_unless_allowed_and_never_for_gimbals_own() {
        let dirs = Dirs::under(Path::new("/home/p"));
        let mut f = Files {
            read_all: true,
            ..Files::default()
        };
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(
            write_gate(&dirs, &f, &p("/home/p/.config/mango/config.conf")),
            WriteGate::Ask
        );
        f.set_folder(&p("/home/p/.config/mango"), Access::Write);
        assert_eq!(
            write_gate(&dirs, &f, &p("/home/p/.config/mango/config.conf")),
            WriteGate::Allowed
        );
        f.set_folder(&p("/home/p/.config/mango/sub"), Access::Never);
        assert_eq!(
            write_gate(&dirs, &f, &p("/home/p/.config/mango/sub/x.conf")),
            WriteGate::Refused(Refusal::Never),
            "the longest folder decides"
        );
        f.set_folder(&p("/home/p"), Access::Write);
        for own in [
            "/home/p/.config/gimbal/agents.json",
            "/home/p/.local/state/gimbal-ai/log",
        ] {
            assert_eq!(
                write_gate(&dirs, &f, &p(own)),
                WriteGate::Refused(Refusal::NeverWrite),
                "{own}"
            );
        }
        assert_eq!(
            write_gate(&dirs, &f, &p("/home/p/.config/gimbal-ai/assistant.json")),
            WriteGate::Refused(Refusal::Secret),
            "on the secrets list too"
        );
        assert_eq!(
            write_gate(&dirs, &f, &p("/home/p/.ssh/authorized_keys")),
            WriteGate::Refused(Refusal::Secret)
        );
    }

    #[test]
    fn system_files_point_at_gimbals_pages() {
        assert_eq!(
            permission_refusal(Path::new("/etc/nixos/configuration.nix")),
            Some(Refusal::System)
        );
        let root = scratch("perm");
        let f = root.join("mine.txt");
        std::fs::write(&f, "x").unwrap();
        assert_eq!(permission_refusal(&f), None);
        assert_eq!(permission_refusal(&root.join("new.txt")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn symlinks_are_followed_before_the_check() {
        let root = scratch("links");
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_test"), "secret").unwrap();
        std::os::unix::fs::symlink(home.join(".ssh/id_test"), home.join("innocent.txt")).unwrap();
        let real = resolve(&home, "innocent.txt").unwrap();
        let f = Files {
            read_all: true,
            ..Files::default()
        };
        assert_eq!(may_read(&home, &f, &real), Err(Refusal::Secret));
        let new = resolve(&home, "brand-new.txt").unwrap();
        assert!(new.ends_with("brand-new.txt"));
        assert!(resolve(&home, "nowhere/x.txt").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_diff_shows_the_change_with_context() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\n";
        let new = "a\nb\nc\nd\nE\nf\ng\nh\n";
        let d = unified_diff(Path::new("/x/c.conf"), old, new);
        assert!(d.starts_with("--- /x/c.conf\n+++ /x/c.conf\n"), "{d}");
        assert!(d.contains("@@ -2,7 +2,7 @@"), "{d}");
        assert!(d.contains("\n-e\n+E\n"), "{d}");
        assert!(d.contains(" b\n c\n d\n"), "{d}");
        assert!(d.contains(" f\n g\n h\n"), "{d}");
        let added = unified_diff(Path::new("/x/new.txt"), "", "one\ntwo\n");
        assert!(added.contains("@@ -0,0 +1,2 @@\n+one\n+two\n"), "{added}");
        let moved = unified_diff(Path::new("/x/y"), "1\n2\n3\n", "1\nx\n3\ny\n");
        assert!(moved.contains("-2\n+x\n 3\n+y\n"), "{moved}");
    }

    #[test]
    fn binary_files_are_told_apart() {
        assert!(looks_like_text(b"hello\n"));
        assert!(!looks_like_text(b"\x7fELF\x00\x01"));
        assert_eq!(kind_of(Path::new("/a.png"), b""), "a picture");
        assert_eq!(kind_of(Path::new("/a"), b"\x7fELF"), "a program");
    }
}
