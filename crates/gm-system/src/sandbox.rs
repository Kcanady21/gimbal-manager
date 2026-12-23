// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs an install command once in a throwaway bubblewrap sandbox, then
//! copies exactly the reviewed results into the real home folder
//! (gimbal-manager-prompts/SCOPE-APPS.md, P6b). All of it runs as the user;
//! gimbald never sees a downloaded script.
//!
//! The sandbox (see `argv`):
//! - an empty fake home, mounted at the real home's path, so paths the
//!   script writes into files and links are already right;
//! - `/usr`, `/nix`, `/opt`, `/lib*` and each entry of `/etc` read-only;
//!   no other folder of the real system (no `/home`, `/root`, `/mnt`, `/run`
//!   beyond NixOS's `/run/current-system`), so no personal file is visible;
//! - the network;
//! - fake `sudo`, `systemctl`, `usermod`... (and, when shown another Linux,
//!   its package tools) that record what they're asked and act as if it
//!   worked; `curl` and `wget` that record their links; `bash` and `sh`
//!   that trace every command into the record (gm-core::sandbox).

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gio::prelude::*;
use gm_core::choices::Choices;
use gm_core::homeapps::{self, HomeApp, HomeApps, ShellLines};
use gm_core::sandbox::{self, Distro, Ending, Entry, EntryKind, Report};

/// Where the sandbox looks from inside.
pub(crate) const INSIDE: &str = "/run/gimbal-sandbox";

/// The longest a run may take.
pub const TIME_LIMIT: Duration = Duration::from_secs(15 * 60);

/// The user's folders the sandbox work touches.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    /// The real home folder: what Install copies into.
    pub home: PathBuf,
    /// Where the record (`commands.json`) lives.
    pub data: PathBuf,
    /// Where sandbox runs are made (and deleted again).
    pub cache: PathBuf,
}

impl Places {
    pub fn user() -> Places {
        Places {
            home: glib::home_dir(),
            data: glib::user_data_dir().join("gimbal-manager"),
            cache: glib::user_cache_dir().join("gimbal-manager"),
        }
    }

    pub fn record_path(&self) -> PathBuf {
        self.data.join(homeapps::FILE_NAME)
    }

    /// The saved choices (`choices.json`, P6c3c).
    pub fn choices_path(&self) -> PathBuf {
        self.data.join(gm_core::choices::FILE_NAME)
    }
}

/// One prepared sandbox run.
#[derive(Debug, Clone)]
pub struct Work {
    pub dir: PathBuf,
    pub command: String,
    pub distro: Distro,
    /// Folders added to this run's PATH after the build tools: packages
    /// the assistant suggested for a failed run and the person accepted
    /// (M42 C3), from Gimbal OS's own software.
    pub extra_path: Vec<PathBuf>,
    /// The Gimbal OS packages (nixpkgs attributes) those folders came from,
    /// in the order added: M48 B2's "Try again with …" and the
    /// assistant's picks. The review offers to keep them (M48 C1).
    pub extra_packages: Vec<String>,
    /// Which try this is: 1 for the first run, one more for each "Try
    /// again with …" (M48 B3).
    pub round: u32,
    /// When it was prepared, in seconds since 1970: log files written
    /// since are the run's own (M42 B1).
    pub started: u64,
}

impl Work {
    pub fn home(&self) -> PathBuf {
        self.dir.join("home")
    }
    /// What the sandbox's own tools write down. The sandbox can write here:
    /// read it only with `read_capped`, and write nothing into it once a run
    /// has started.
    pub fn record(&self) -> PathBuf {
        self.dir.join("record")
    }
    /// What Gimbal Manager notes about a run from outside (`netrec`). Never
    /// shown to the sandbox.
    pub fn watched(&self) -> PathBuf {
        self.dir.join("watched")
    }
    fn bin(&self) -> PathBuf {
        self.dir.join("bin")
    }
    fn etc(&self) -> PathBuf {
        self.dir.join("etc")
    }
}

fn err(what: &str, e: impl std::fmt::Display) -> String {
    format!("{what}: {e}")
}

/// Where gimbal-nix puts the sandbox's build tools (gcc, make,
/// pkg-config, python3, binutils; its packages/sandbox-tools.nix, M42 A1).
pub const BUILD_TOOLS: &str = "/etc/gimbal/sandbox-tools/bin";

/// The build tools' folder as the sandbox sees it: `GIMBAL_SANDBOX_TOOLS`
/// when set (the test set's own copy), else `BUILD_TOOLS`, with links
/// followed, and only when it's in the Nix store (the sandbox shows `/nix`
/// and nothing else of the home or `/run`). `None` on a system without
/// them (before gimbal-nix has them).
pub fn build_tools() -> Option<PathBuf> {
    let dir = std::env::var_os("GIMBAL_SANDBOX_TOOLS")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(BUILD_TOOLS));
    fs::canonicalize(dir)
        .ok()
        .filter(|d| d.starts_with("/nix/store/") && d.is_dir())
}

/// The sandbox's PATH: its own tools, `~/.local/bin`, the computer's
/// folders (less `/run/wrappers` and `/run/user`), then the build tools
/// and a run's extra folders, so a program the person installed wins.
pub fn sandbox_path(own_bin: &str, local_bin: &str, host: &str, after: &[PathBuf]) -> String {
    let mut path: Vec<String> = vec![own_bin.to_string(), local_bin.to_string()];
    for d in host.split(':') {
        if !d.is_empty()
            && !d.starts_with("/run/wrappers")
            && !d.starts_with("/run/user")
            && !path.iter().any(|p| p == d)
        {
            path.push(d.to_string());
        }
    }
    for d in after {
        let d = s(d);
        if !path.contains(&d) {
            path.push(d);
        }
    }
    path.join(":")
}

/// The PATH a run gets (inside the sandbox): its own tools, then
/// `sandbox_path`'s order. M42 A2: installers that compile (node-gyp,
/// Python sources, make) find gimbal-nix's build tools after the
/// computer's own programs, then the run's extra packages.
pub fn run_path(work: &Work, places: &Places) -> String {
    let host_path = std::env::var("PATH")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    let own_bin = format!("{INSIDE}/bin");
    let local_bin = s(&places.home.join(".local/bin"));
    let after: Vec<PathBuf> = build_tools()
        .into_iter()
        .chain(
            work.extra_path
                .iter()
                .filter(|d| d.starts_with("/nix/store/"))
                .cloned(),
        )
        .collect();
    sandbox_path(&own_bin, &local_bin, &host_path, &after)
}

/// Whether the run could find program `name` on its PATH (M48 A1),
/// looked up from outside after it ended: the sandbox's own tools and
/// fake home stand in for their inside paths, and only what the sandbox
/// shows of the system counts (`/usr`, `/opt`, `/nix`, `/bin`…,
/// `/run/current-system`, `/etc`).
pub fn on_run_path(work: &Work, places: &Places, name: &str) -> bool {
    let own_bin = format!("{INSIDE}/bin");
    run_path(work, places).split(':').any(|dir| {
        let real = if dir == own_bin {
            work.bin()
        } else if let Ok(rel) = Path::new(dir).strip_prefix(&places.home) {
            work.home().join(rel)
        } else {
            let shown = [
                "/usr",
                "/opt",
                "/nix",
                "/bin",
                "/sbin",
                "/lib",
                "/etc",
                "/run/current-system",
            ]
            .iter()
            .any(|top| dir == *top || dir.starts_with(&format!("{top}/")));
            if !shown {
                return false;
            }
            PathBuf::from(dir)
        };
        let p = real.join(name);
        p.is_file() || p.is_symlink()
    })
}

/// A program on PATH that the sandbox can see too (under `/usr`, `/nix`,
/// `/opt` or `/bin`), with links followed.
pub fn system_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let p = fs::canonicalize(dir.join(name)).ok()?;
        let visible = ["/usr/", "/nix/", "/opt/", "/bin/", "/sbin/"]
            .iter()
            .any(|top| p.starts_with(top));
        let runnable = fs::metadata(&p)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        (visible && runnable).then_some(p)
    })
}

/// The fake commands. One script, linked under every name.
fn tool_script(real: &[(&str, PathBuf)]) -> String {
    let mut reals = String::new();
    for (name, path) in real {
        reals.push_str(&format!("  {name}) REAL='{}' ;;\n", path.display()));
    }
    format!(
        r#"#!{INSIDE}/real-bash
# Gimbal Manager's sandbox: fake commands that record what they're asked.
R={INSIDE}/record
# One write per record: in `curl ... | sudo tee ...` both sides record at
# once, and records written in pieces interleaved and were lost (found by
# the install-script test set, P6c4).
rec() {{
  local a line=$1
  shift
  for a in "$@"; do line+=$'\037'"${{a//$'\n'/ }}"; done
  printf '%s\n' "$line" >> "$R/events"
}}
name=${{0##*/}}
# Inside a script run by the fake sudo (P6d B): is any target of this file
# command outside the home folder and /tmp? Targets: every path for mkdir,
# rm, tee, chmod and chown (after the mode or owner); for install -d every
# path; for install, cp, mv and ln the last one or -t's; for tar, -C's when
# extracting.
outside() {{
  local cmd=$1 a seen=0 extract=0 dir_mode=0 next=""
  shift
  local paths=() targets=()
  for a in "$@"; do
    if [ -n "$next" ]; then
      case $next in t|C) targets+=("$a") ;; esac
      next=""; continue
    fi
    case $cmd:$a in
      install:-d|install:--directory) dir_mode=1 ;;
      install:-m|install:-o|install:-g|install:-S) next=v ;;
      gpg:-o|gpg:--output) next=t ;;
      gpg:--output=*) targets+=("${{a#*=}}") ;;
      *:-t) next=t ;;
      *:--target-directory=*) targets+=("${{a#*=}}") ;;
      tar:-C|tar:--directory) next=C ;;
      tar:--directory=*) targets+=("${{a#*=}}") ;;
      tar:--extract|tar:--get) extract=1 ;;
      tar:-*x*) extract=1; [[ $a == *f ]] && next=v ;;
      tar:-*f) next=v ;;
      tar:x*) [ $seen = 0 ] && extract=1 ;;
      *:--) ;;
      *:-*) ;;
      chmod:*|chown:*) [ $seen = 0 ] && seen=1 || paths+=("$a") ;;
      *) paths+=("$a"); seen=1 ;;
    esac
  done
  case $cmd in
    mkdir|rm|tee|chmod|chown) targets+=("${{paths[@]}}") ;;
    install) if [ $dir_mode = 1 ]; then targets+=("${{paths[@]}}");
             elif [ ${{#targets[@]}} -eq 0 ] && [ ${{#paths[@]}} -gt 0 ]; then targets+=("${{paths[-1]}}"); fi ;;
    cp|mv|ln) [ ${{#targets[@]}} -eq 0 ] && [ ${{#paths[@]}} -gt 1 ] && targets+=("${{paths[-1]}}") ;;
    tar) [ $extract = 1 ] || targets=() ;;
  esac
  for a in "${{targets[@]}}"; do
    [[ $a == /* ]] || a=$PWD/$a
    case $a/ in
      "$HOME"/*|/tmp/*|/dev/*|/proc/*|{INSIDE}/*) ;;
      *) return 0 ;;
    esac
  done
  return 1
}}
case $name in
  sudo|doas|pkexec)
    orig=("$@")
    while [ $# -gt 0 ]; do
      case $1 in
        -u|-g|-p|-C|-h|-U|-D|-r|-t|--user|--group|--prompt) shift 2 ;;
        --) shift; break ;;
        -*) shift ;;
        *) break ;;
      esac
    done
    inner=${{1:-}}
    inner=${{inner##*/}}
    # `sudo sh -c '…'` gives its commands on the line: they stay one root
    # line, as before, since a redirection in them (`echo … >
    # /etc/apt/…`, Docker's) can't be recorded (found by the test set).
    with_c=0
    for a in "${{@:2}}"; do
      case $a in --) break ;; --*) ;; -*c*) with_c=1 ;; esac
    done
    case $inner:$with_c in
      bash:0|sh:0|dash:0|zsh:0)
        # A script for root (`curl … | sudo bash`): run it here, as the
        # user, where what needs root is recorded instead (P6d B). The
        # `sudo bash` itself isn't a change, so it isn't recorded.
        shift
        sh_path={INSIDE}/bin/$inner
        [ -x "$sh_path" ] || sh_path={INSIDE}/bin/bash
        GIMBAL_SANDBOX_ROOTSHELL=1 exec "$sh_path" "$@" ;;
    esac
    # `sudo id -u` only asks who it would be: not a change.
    case $inner in id|whoami) ;; *) rec root "$name" "${{orig[@]}}" ;; esac
    [ $# -eq 0 ] && exit 0
    case $inner in
      curl|wget|bash|sh|dash|zsh) exit 0 ;;
      # A file command or `id` for root: as in a root script (outside the
      # home folder it acts as if it worked; recorded above, once).
      id|whoami|install|cp|mv|ln|mkdir|rm|tee|chmod|chown|tar|gpg)
        shift
        GIMBAL_SANDBOX_ROOTSHELL=1 GIMBAL_SANDBOX_SUDO=1 exec "{INSIDE}/bin/$inner" "$@" ;;
    esac
    if [ -x "{INSIDE}/bin/$inner" ]; then
      shift
      GIMBAL_SANDBOX_SUDO=1 exec "{INSIDE}/bin/$inner" "$@"
    fi
    exit 0 ;;
  id|whoami|install|cp|mv|ln|mkdir|rm|tee|chmod|chown|tar)
    # `exec -a`: NixOS's coreutils is one program that is whichever tool
    # it's started as (found in the build VM).
    case $name in
{reals}    esac
    [ -z "${{GIMBAL_SANDBOX_ROOTSHELL:-}}" ] && exec -a "$name" "$REAL" "$@"
    case $name in
      whoami) echo root; exit 0 ;;
      id)
        case " $* " in
          *" -un "*|*" -nu "*|*" -gn "*|*" -ng "*|*" -u\ -n "*|*" -n\ -u "*) echo root; exit 0 ;;
          *" -u "*|*" -g "*|*" -ur "*|*" -gr "*) echo 0; exit 0 ;;
        esac
        [ $# -eq 0 ] && {{ echo "uid=0(root) gid=0(root) groups=0(root)"; exit 0; }}
        exec -a "$name" "$REAL" "$@" ;;
    esac
    if outside "$name" "$@"; then
      [ "${{GIMBAL_SANDBOX_SUDO:-0}}" = 1 ] || rec root "$name" "$@"
      # tee still passes its input on.
      [ "$name" = tee ] && exec cat
      # tar reading its archive from the pipe: let the writer finish.
      [ "$name" = tar ] && case " $* " in *" - "*) cat >/dev/null ;; esac
      exit 0
    fi
    exec -a "$name" "$REAL" "$@" ;;
  gpg)
    case $name in
{reals}    esac
    if [ -n "${{GIMBAL_SANDBOX_ROOTSHELL:-}}" ] && outside gpg "$@"; then
      [ "${{GIMBAL_SANDBOX_SUDO:-0}}" = 1 ] || rec root gpg "$@"
      # The key comes down a pipe: let the writer finish.
      [ -t 0 ] || cat >/dev/null
      exit 0
    fi
    [ -n "${{REAL:-}}" ] && exec -a gpg "$REAL" "$@"
    printf 'missing\037gpg\n' >> "$R/events"
    echo "gpg: command not found" >&2
    exit 127 ;;
  curl|wget)
    case $name in
{reals}    esac
    cap="download-$$-$RANDOM"
    rec download "$cap" "$name" "$@"
    set -o pipefail
    "$REAL" "$@" | tee -p >(head -c 1048576 > "$R/$cap")
    exit ;;
  lsb_release)
    IFS='|' read -r id rel code desc < {INSIDE}/lsb
    short=0; out=()
    for a in "$@"; do
      case $a in
        --short) short=1 ;;
        --id) out+=(i) ;;
        --release) out+=(r) ;;
        --codename) out+=(c) ;;
        --description) out+=(d) ;;
        --all) out+=(i d r c) ;;
        -*) f=${{a#-}}
            [[ $f == *s* ]] && short=1
            [[ $f == *a* ]] && out+=(i d r c)
            [[ $f == *i* ]] && out+=(i)
            [[ $f == *d* ]] && out+=(d)
            [[ $f == *r* ]] && out+=(r)
            [[ $f == *c* ]] && out+=(c) ;;
      esac
    done
    [ ${{#out[@]}} -eq 0 ] && out=(i d r c)
    for k in "${{out[@]}}"; do
      case $k in
        i) l="Distributor ID:"; v=$id ;;
        d) l="Description:"; v=$desc ;;
        r) l="Release:"; v=$rel ;;
        c) l="Codename:"; v=$code ;;
      esac
      if [ $short = 1 ]; then echo "$v"; else printf '%s\t%s\n' "$l" "$v"; fi
    done
    exit 0 ;;
  systemctl|service)
    case " $* " in
      *" --version "*) echo "systemd 258 (258)"; exit 0 ;;
      *" is-active "*|*" status "*) echo inactive; exit 3 ;;
      *" is-enabled "*) echo disabled; exit 1 ;;
      *" is-system-running "*|*" show-environment "*) echo running; exit 0 ;;
    esac ;;
  dpkg|dpkg-query)
    case ${{1:-}} in
      --print-architecture) echo amd64; exit 0 ;;
      -s|--status|-l|--list|-L|--listfiles|-S|--search|-W|--show|--get-selections) exit 1 ;;
    esac ;;
  apt-cache) exit 0 ;;
  apt|apt-get)
    # Ubuntu 24.04's apt, for scripts that check its version (Brave's;
    # found by the install-script test set, P6c4). Not recorded.
    case ${{1:-}} in
      -v|--version) echo "apt 2.7.14 (amd64)"; exit 0 ;;
    esac ;;
esac
# Inside a script run by the fake sudo, a fake tool needs root as it is.
if [ -n "${{GIMBAL_SANDBOX_ROOTSHELL:-}}" ] && [ "${{GIMBAL_SANDBOX_SUDO:-0}}" != 1 ]; then
  rec root "$name" "$@"
else
  rec tool "${{GIMBAL_SANDBOX_SUDO:-0}}" "$name" "$@"
fi
exit 0
"#
    )
}

/// `bash` and `sh`: the real bash with every command traced.
fn shell_script(name: &str) -> String {
    let posix = if name == "sh" { " --posix" } else { "" };
    format!(
        "#!{INSIDE}/real-bash\nexec 9>>{INSIDE}/record/trace\nexport BASH_XTRACEFD=9 PS4='+ '\nexec -a {name} {INSIDE}/real-bash{posix} -x \"$@\"\n"
    )
}

fn write_exec(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|e| err("couldn't write the sandbox's tools", e))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|e| err("couldn't write the sandbox's tools", e))
}

/// Makes the run's folder: the fake home (with empty stand-ins for the
/// shell files the real home has, so scripts that only edit existing ones
/// still do), the fake tools, and the Linux it's shown.
pub fn prepare(places: &Places, command: &str, distro: Distro) -> Result<Work, String> {
    let stamp = glib::DateTime::now_utc()
        .map(|d| {
            d.format("%Y%m%d-%H%M%S")
                .map(|s| s.to_string())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    // Unique even for two runs in the same second (Run again).
    static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = places
        .cache
        .join("sandbox")
        .join(format!("run-{stamp}-{}-{n}", std::process::id()));
    let _ = discard_dir(&dir);
    let work = Work {
        dir,
        command: command.to_string(),
        distro,
        extra_path: Vec::new(),
        extra_packages: Vec::new(),
        round: 1,
        started: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    // ~/.local/bin exists and is on PATH, as on Gimbal OS
    // (localBinInPath) and Ubuntu: direnv's installer, for one, needs a
    // writable folder on PATH (install-script test set, P6c4). Left empty,
    // it isn't copied.
    for d in [
        work.home(),
        work.home().join(".local/bin"),
        work.record(),
        work.watched(),
        work.bin(),
        work.etc(),
    ] {
        fs::create_dir_all(&d).map_err(|e| err("couldn't make the sandbox", e))?;
    }
    for f in sandbox::SHELL_FILES {
        if places.home.join(f).exists() {
            let p = work.home().join(f);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).map_err(|e| err("couldn't make the sandbox", e))?;
            }
            fs::write(&p, "").map_err(|e| err("couldn't make the sandbox", e))?;
        }
    }
    fs::write(work.record().join("events"), "").map_err(|e| err("couldn't make the sandbox", e))?;
    fs::write(work.record().join("trace"), "").map_err(|e| err("couldn't make the sandbox", e))?;

    let real: Vec<(&str, PathBuf)> = sandbox::DOWNLOAD_TOOLS
        .iter()
        .chain(sandbox::ROOT_AWARE_TOOLS)
        .chain(sandbox::KEY_TOOLS)
        .filter_map(|t| system_program(t).map(|p| (*t, p)))
        .collect();
    let tool = work.bin().join("tool");
    write_exec(&tool, &tool_script(&real))?;
    let names = sandbox::FAKE_TOOLS
        .iter()
        .chain(distro.package_tools())
        .chain(real.iter().map(|(n, _)| n))
        .chain(
            sandbox::KEY_TOOLS
                .iter()
                .filter(|t| !real.iter().any(|(n, _)| n == *t)),
        );
    for name in names {
        std::os::unix::fs::symlink("tool", work.bin().join(name))
            .map_err(|e| err("couldn't write the sandbox's tools", e))?;
    }
    for shell in ["bash", "sh"] {
        write_exec(&work.bin().join(shell), &shell_script(shell))?;
    }
    if let Some(text) = distro.os_release() {
        fs::write(work.etc().join("os-release"), text)
            .map_err(|e| err("couldn't make the sandbox", e))?;
    }
    for (name, text) in distro.etc_files() {
        fs::write(work.etc().join(name), text).map_err(|e| err("couldn't make the sandbox", e))?;
    }
    if let Some([id, rel, code, desc]) = distro.lsb() {
        fs::write(work.dir.join("lsb"), format!("{id}|{rel}|{code}|{desc}\n"))
            .map_err(|e| err("couldn't make the sandbox", e))?;
    }
    Ok(work)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Recreates a folder's entries: links as links, the rest bound read-only.
fn mirror(args: &mut Vec<String>, dir: &Path, skip: &[&str]) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        if skip.iter().any(|s| OsStr::new(s) == name) {
            continue;
        }
        let p = e.path();
        match fs::read_link(&p) {
            Ok(target) => args.extend(["--symlink".into(), s(&target), s(&p)]),
            Err(_) => args.extend(["--ro-bind-try".into(), s(&p), s(&p)]),
        }
    }
}

/// bubblewrap's arguments, then the command run by the traced bash.
/// `dns`: the resolver the sandbox must use instead of the system's (M50
/// A: the system's is on loopback, which pasta's network can't reach).
/// `extra`: more bubblewrap arguments, after the home folder's (M50 B's
/// trial launch: its hidden screen).
pub fn argv(
    work: &Work,
    places: &Places,
    dns: Option<&str>,
    extra: &[String],
) -> Result<Vec<String>, String> {
    let bwrap = system_program("bwrap")
        .ok_or("Bubblewrap (bwrap) isn't installed, so Gimbal Manager can't run a sandbox.")?;
    let bash = system_program("bash").ok_or("bash isn't installed.")?;
    let mut a: Vec<String> = vec![s(&bwrap)];
    a.extend(
        [
            "--die-with-parent",
            "--new-session",
            "--unshare-all",
            "--share-net",
            "--cap-drop",
            "ALL",
            "--clearenv",
        ]
        .map(String::from),
    );
    // The person's own user inside, always: pasta's network (M50 A) maps
    // them to root, and installers and apps refuse to run as root, or do
    // something else there.
    a.extend([
        "--unshare-user".into(),
        "--uid".into(),
        rustix::process::getuid().as_raw().to_string(),
        "--gid".into(),
        rustix::process::getgid().as_raw().to_string(),
    ]);
    for top in ["/usr", "/opt", "/nix"] {
        if Path::new(top).is_dir() {
            a.extend(["--ro-bind".into(), top.into(), top.into()]);
        }
    }
    for top in ["/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32"] {
        let p = Path::new(top);
        if let Ok(target) = fs::read_link(p) {
            a.extend(["--symlink".into(), s(&target), top.into()]);
        } else if p.is_dir() {
            a.extend(["--ro-bind".into(), top.into(), top.into()]);
        }
    }
    a.extend(
        [
            "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/var", "--dir",
            "/var/tmp", "--tmpfs", "/run", "--tmpfs", "/home",
        ]
        .map(String::from),
    );
    // NixOS: the system's programs and nix-ld's loader live here.
    if let Ok(target) = fs::read_link("/run/current-system") {
        a.extend(["--symlink".into(), s(&target), "/run/current-system".into()]);
    }

    // /etc, entry by entry, so the Linux shown can be swapped in.
    let mut replaced: Vec<&str> = work.distro.etc_files().iter().map(|(n, _)| *n).collect();
    if work.distro.os_release().is_some() {
        replaced.push("os-release");
    }
    if let Some(d) = dns {
        fs::write(work.etc().join("resolv.conf"), format!("nameserver {d}\n"))
            .map_err(|e| err("couldn't make the sandbox", e))?;
        replaced.push("resolv.conf");
    }
    a.extend(["--dir".into(), "/etc".into()]);
    mirror(&mut a, Path::new("/etc"), &replaced);
    for name in &replaced {
        a.extend([
            "--ro-bind".into(),
            s(&work.etc().join(name)),
            format!("/etc/{name}"),
        ]);
    }
    if work.distro.os_release().is_some() && Path::new("/usr/lib/os-release").exists() {
        a.extend([
            "--ro-bind".into(),
            s(&work.etc().join("os-release")),
            "/usr/lib/os-release".into(),
        ]);
    }

    // The sandbox's own tools.
    a.extend([
        "--ro-bind".into(),
        s(&work.bin()),
        format!("{INSIDE}/bin"),
        "--bind".into(),
        s(&work.record()),
        format!("{INSIDE}/record"),
        "--ro-bind".into(),
        s(&bash),
        format!("{INSIDE}/real-bash"),
    ]);
    if work.distro.lsb().is_some() {
        a.extend([
            "--ro-bind".into(),
            s(&work.dir.join("lsb")),
            format!("{INSIDE}/lsb"),
        ]);
    }
    // Scripts that name /bin/bash or /bin/sh get the traced shells too.
    // Where the system has no /bin/bash (NixOS), the folder is rebuilt
    // with it added.
    for dir in ["/bin", "/usr/bin"] {
        let p = Path::new(dir);
        if p.is_symlink() || !p.is_dir() {
            continue;
        }
        if p.join("bash").exists() {
            for shell in ["bash", "sh"] {
                if p.join(shell).exists() {
                    a.extend([
                        "--ro-bind".into(),
                        s(&work.bin().join(shell)),
                        format!("{dir}/{shell}"),
                    ]);
                }
            }
        } else {
            a.extend(["--tmpfs".into(), dir.into()]);
            mirror(&mut a, p, &["bash", "sh"]);
            for shell in ["bash", "sh"] {
                a.extend([
                    "--ro-bind".into(),
                    s(&work.bin().join(shell)),
                    format!("{dir}/{shell}"),
                ]);
            }
        }
    }
    a.extend([
        "--bind".into(),
        s(&work.home()),
        s(&places.home),
        "--chdir".into(),
        s(&places.home),
    ]);
    a.extend(extra.iter().cloned());

    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let user = env("USER").unwrap_or_else(|| glib::user_name().to_string_lossy().into_owned());
    let path = run_path(work, places);
    let mut setenv = |k: &str, v: String| a.extend(["--setenv".into(), k.into(), v]);
    setenv("HOME", s(&places.home));
    setenv("USER", user.clone());
    setenv("LOGNAME", user);
    setenv("SHELL", env("SHELL").unwrap_or_else(|| "/bin/bash".into()));
    setenv("PATH", path);
    setenv("LANG", env("LANG").unwrap_or_else(|| "C.UTF-8".into()));
    setenv("TERM", "dumb".into());
    setenv("GIMBAL_SANDBOX", "1".into());
    for k in [
        "NIX_LD",
        "NIX_LD_LIBRARY_PATH",
        "SSL_CERT_FILE",
        "NIX_SSL_CERT_FILE",
        "CURL_CA_BUNDLE",
    ] {
        if let Some(v) = env(k) {
            setenv(k, v);
        }
    }
    setenv(
        "BASH_FUNC_command_not_found_handle%%",
        format!(
            "() {{ printf 'missing\\037%s\\n' \"$1\" >> {INSIDE}/record/events; printf '%s: command not found\\n' \"$1\" >&2; return 127; }}"
        ),
    );
    // A terminal of its own (P6d A1): util-linux `script` gives the command
    // a pseudo-terminal made here, so an installer's question reaches
    // Gimbal Manager instead of failing on /dev/tty. `--new-session` stays,
    // so it never reaches a real terminal. `-E never`: answers aren't
    // copied into the output (a password stays out of the log). Without
    // `script`, the command runs as before.
    let inner = format!(
        "exec env SHELL={} {INSIDE}/bin/bash -c {}",
        sandbox::shell_words(&[env("SHELL").unwrap_or_else(|| "/bin/bash".into())]),
        sandbox::shell_words(std::slice::from_ref(&work.command))
    );
    match system_program("script") {
        Some(script) => {
            a.extend([
                "--setenv".into(),
                "SHELL".into(),
                format!("{INSIDE}/real-bash"),
            ]);
            a.extend([
                s(&script),
                "-q".into(),
                "-e".into(),
                "-f".into(),
                "-E".into(),
                "never".into(),
                "-c".into(),
                inner,
                "/dev/null".into(),
            ]);
        }
        None => a.extend([
            format!("{INSIDE}/bin/bash"),
            "-c".into(),
            work.command.clone(),
        ]),
    }
    Ok(a)
}

/// What a run calls with each question (`None`: the question went away).
type QuestionHandler = Box<dyn Fn(Option<&sandbox::Question>)>;

/// Stops a run from the page (Stop, or the time limit), and carries the
/// installer's questions and their answers (P6d A).
#[derive(Default)]
pub struct Control {
    child: RefCell<Option<gio::Subprocess>>,
    stopped: Cell<bool>,
    timed_out: Cell<bool>,
    /// Waiting for an answer: the time limit doesn't count it (A5).
    waiting: Cell<bool>,
    asked: RefCell<Option<sandbox::Question>>,
    on_question: RefCell<Option<QuestionHandler>>,
    answers: RefCell<Vec<sandbox::Answer>>,
    /// `TIME_LIMIT` unless a test sets a shorter one.
    limit: Cell<Option<Duration>>,
    /// A full-screen screen the installer opened (atuin's setup): since
    /// when, and how many of `CLOSE_KEYS` were sent to close it.
    full_screen: Cell<Option<(std::time::Instant, usize)>>,
    /// That screen was drawn without a full-screen switch (a curses menu
    /// on the dumb terminal), so ordinary output means it closed (M36).
    drawn_screen: Cell<bool>,
    /// Lines Gimbal Manager adds to the log, shown with the next output.
    notes: RefCell<Vec<String>>,
    /// The run's record folder (its `trace` names the commands it ran),
    /// read when it's stopped (M36).
    record: RefCell<Option<PathBuf>>,
}

/// How many of the last traced commands a stopped run's log gets (M36).
const LAST_COMMANDS: usize = 10;

/// What closes a full-screen screen the run dialog can't show, one after
/// another, three seconds apart: Escape, `q`, Ctrl+C; then the run stops
/// (found by the install-script test set: atuin's setup, P6d).
const CLOSE_KEYS: [&[u8]; 3] = [b"\x1b", b"q", b"\x03"];

impl Control {
    pub fn stop(&self) {
        if self.stopped.replace(true) {
            return;
        }
        if let Some(c) = self.child.borrow().as_ref() {
            // What it was doing, for the log, before it's gone (M36).
            let pid = c.identifier().and_then(|p| p.parse::<i32>().ok());
            let record = self.record.borrow().clone();
            self.notes
                .borrow_mut()
                .extend(still_running(pid, record.as_deref()));
            // pasta, strace and bubblewrap's children don't all go with
            // their parent (M50 A).
            if let Some(pid) = pid {
                crate::netrec::kill_tree(pid);
            }
            c.force_exit();
        }
    }

    /// Whether Stop (or the time limit) stopped the run.
    pub fn was_stopped(&self) -> bool {
        self.stopped.get()
    }

    /// A shorter time limit, for tests.
    pub fn set_time_limit(&self, limit: Duration) {
        self.limit.set(Some(limit));
    }

    /// Called with each question the installer waits on, and with `None`
    /// when it went on without one (it wasn't a question after all).
    pub fn on_question(&self, f: impl Fn(Option<&sandbox::Question>) + 'static) {
        self.on_question.replace(Some(Box::new(f)));
    }

    /// The question being waited on, if any.
    pub fn question(&self) -> Option<sandbox::Question> {
        self.asked.borrow().clone()
    }

    /// Sends an answer (`""` = the default, Enter alone) to the question
    /// being waited on. A secret's answer is sent but never kept (A4).
    pub fn answer(&self, text: &str) {
        let Some(q) = self.asked.take() else {
            return;
        };
        self.waiting.set(false);
        // Enter is a carriage return: programs reading keys (Deno's
        // prompt) want `\r`, and the terminal turns it into a newline for
        // those reading lines (found in the build VM).
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(b'\r');
        self.send(&bytes);
        let answer = sandbox::Answer {
            question: q.text,
            answer: if q.secret {
                String::new()
            } else {
                text.to_string()
            },
            secret: q.secret,
        };
        self.notes
            .borrow_mut()
            .push(format!("(You answered: {})", answer.shown()));
        self.answers.borrow_mut().push(answer);
    }

    /// The questions answered so far, for the review (A3).
    pub fn answers(&self) -> Vec<sandbox::Answer> {
        self.answers.borrow().clone()
    }

    fn send(&self, bytes: &[u8]) {
        if let Some(stdin) = self.child.borrow().as_ref().and_then(|c| c.stdin_pipe()) {
            let _ = stdin.write_all(bytes, gio::Cancellable::NONE);
            let _ = stdin.flush(gio::Cancellable::NONE);
        }
    }

    /// Waits on a question: the run does this itself; stand-in runs (the
    /// UI tests' fake) call it to ask one.
    pub fn ask(&self, q: sandbox::Question) {
        // The question leaves the output for the dialog; the log keeps it
        // (M36: Kyle's Hermes log had lost every prompt).
        self.notes
            .borrow_mut()
            .push(format!("(Gimbal Manager asked you: {})", q.text));
        self.waiting.set(true);
        self.asked.replace(Some(q.clone()));
        if let Some(f) = self.on_question.borrow().as_ref() {
            f(Some(&q));
        }
    }

    fn moved_on(&self) {
        if self.asked.take().is_some() {
            self.waiting.set(false);
            if let Some(f) = self.on_question.borrow().as_ref() {
                f(None);
            }
        }
    }
}

/// What a run was doing when it was stopped, for its log (M36): the
/// programs still running in it (children of bubblewrap `pid`, without
/// bubblewrap and `script` themselves) and the last commands its traced
/// shells ran (`record`'s `trace`). Empty when there's nothing to say.
fn still_running(pid: Option<i32>, record: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(pid) = pid {
        let programs: Vec<String> = descendants(pid)
            .into_iter()
            .filter_map(|p| {
                let raw = fs::read(format!("/proc/{p}/cmdline")).ok()?;
                let words: Vec<String> = raw
                    .split(|b| *b == 0)
                    .filter(|w| !w.is_empty())
                    .map(|w| String::from_utf8_lossy(w).into_owned())
                    .collect();
                let first = words.first()?;
                let name = first.rsplit('/').next().unwrap_or(first);
                if matches!(name, "bwrap" | "script" | "pasta" | "strace") {
                    return None;
                }
                Some(format!("  {}", shorten(&words.join(" "), 200)))
            })
            .collect();
        if !programs.is_empty() {
            out.push("(Still running when it was stopped:)".to_string());
            out.extend(programs);
        }
    }
    if let Some(record) = record {
        let trace = read_capped(&record.join("trace"), 64 * 1024, true);
        let last: Vec<String> = trace
            .lines()
            .filter(|l| l.starts_with('+'))
            .map(|l| format!("  {}", shorten(l, 200)))
            .collect();
        let last = &last[last.len().saturating_sub(LAST_COMMANDS)..];
        if !last.is_empty() {
            out.push("(The last commands it ran:)".to_string());
            out.extend(last.iter().cloned());
        }
    }
    out
}

/// Every process under `root` (not `root` itself), oldest first, from
/// /proc's parent ids.
pub(crate) fn descendants(root: i32) -> Vec<i32> {
    let parents: Vec<(i32, i32)> = fs::read_dir("/proc")
        .map(|d| {
            d.filter_map(|e| {
                let pid: i32 = e.ok()?.file_name().to_str()?.parse().ok()?;
                let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
                // `pid (comm) state ppid …`; comm may hold spaces and ')'.
                let after = &stat[stat.rfind(')')? + 1..];
                let ppid = after.split_whitespace().nth(1)?.parse().ok()?;
                Some((pid, ppid))
            })
            .collect()
        })
        .unwrap_or_default();
    let mut found = vec![root];
    let mut i = 0;
    while i < found.len() {
        let p = found[i];
        found.extend(parents.iter().filter(|(_, pp)| *pp == p).map(|(c, _)| *c));
        i += 1;
    }
    found.remove(0);
    found.sort_unstable();
    found
}

/// `text` cut to `max` characters, with … when cut.
fn shorten(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

/// Runs the sandbox, handing each output line to `line`. Returns how it
/// ended and everything it printed (the last 2 MB).
pub async fn run(
    work: &Work,
    places: &Places,
    control: Rc<Control>,
    mut line: impl FnMut(&str),
) -> Result<(Ending, String), String> {
    // M50 A: a network of its own, recorded. Without pasta it runs as
    // before, on the computer's network, and the review says so.
    let recorder = crate::netrec::start(&work.watched(), gm_core::netrec::Phase::Install);
    let mut argv = argv(
        work,
        places,
        recorder.as_ref().ok().and_then(|r| r.dns.as_deref()),
        &[],
    )?;
    if let Ok(r) = &recorder {
        argv = r.prefix.iter().cloned().chain(argv).collect();
    }
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let child = gio::Subprocess::newv(
        &args,
        gio::SubprocessFlags::STDIN_PIPE
            | gio::SubprocessFlags::STDOUT_PIPE
            | gio::SubprocessFlags::STDERR_MERGE,
    )
    .map_err(|e| err("couldn't start the sandbox", e))?;
    control.child.replace(Some(child.clone()));
    control.record.replace(Some(work.record()));
    let done = Rc::new(Cell::new(false));
    // The unfinished last line, when output last arrived, and the finished
    // lines since the last question (a prompt can end its line, P6d).
    let pending: Rc<RefCell<(String, std::time::Instant, Vec<String>)>> = Rc::new(RefCell::new((
        String::new(),
        std::time::Instant::now(),
        Vec::new(),
    )));
    // The ticker's source, removed when the run ends (or by itself at the
    // time limit), so nothing of the run is left on the main context.
    let ticker: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    {
        // Every quarter second: the time limit, counting only time not spent
        // waiting for an answer (A5), and an unfinished line that has been
        // quiet for a second and reads as a question (A2).
        let control = control.clone();
        let done = done.clone();
        let pending = pending.clone();
        let mut active = Duration::ZERO;
        let me = ticker.clone();
        let id = glib::timeout_add_local(Duration::from_millis(250), move || {
            if done.get() {
                me.replace(None);
                return glib::ControlFlow::Break;
            }
            if !control.waiting.get() {
                active += Duration::from_millis(250);
            }
            if active >= control.limit.get().unwrap_or(TIME_LIMIT) {
                control.timed_out.set(true);
                control.stop();
                me.replace(None);
                return glib::ControlFlow::Break;
            }
            if let Some((since, sent)) = control.full_screen.get() {
                let wait = if sent == 0 { 1 } else { 3 };
                if since.elapsed() >= Duration::from_secs(wait) {
                    if sent == 0 {
                        control.notes.borrow_mut().push(
                            "(Gimbal Manager can't show the installer's full-screen screen, \
                             so it was closed.)"
                                .to_string(),
                        );
                    }
                    match CLOSE_KEYS.get(sent) {
                        Some(key) => {
                            control.send(key);
                            control
                                .full_screen
                                .set(Some((std::time::Instant::now(), sent + 1)));
                        }
                        None => {
                            control.full_screen.set(None);
                            control.stop();
                        }
                    }
                }
            } else if control.asked.borrow().is_none() {
                let q = {
                    let p = pending.borrow();
                    (p.1.elapsed() >= Duration::from_secs(1))
                        .then(|| {
                            sandbox::question(&p.0).or_else(|| {
                                let mut lines = p.2.clone();
                                lines.push(p.0.clone());
                                sandbox::question_in_lines(&lines)
                            })
                        })
                        .flatten()
                };
                if let Some(q) = q {
                    let mut p = pending.borrow_mut();
                    p.0.clear();
                    p.2.clear();
                    drop(p);
                    control.ask(q);
                }
            }
            glib::ControlFlow::Continue
        });
        ticker.replace(Some(id));
    }
    let mut output = String::new();
    if let Some(stdout) = child.stdout_pipe() {
        loop {
            let bytes = match stdout
                .read_bytes_future(8192, glib::Priority::DEFAULT)
                .await
            {
                Ok(b) if !b.is_empty() => b,
                _ => break,
            };
            let mut text = {
                let mut p = pending.borrow_mut();
                p.1 = std::time::Instant::now();
                std::mem::take(&mut p.0)
            };
            let chunk = String::from_utf8_lossy(&bytes);
            // A full-screen screen opened or closed (the last one counts).
            let opened = ["\x1b[?1049h", "\x1b[?1047h", "\x1b[?47h"]
                .iter()
                .filter_map(|c| chunk.rfind(c))
                .max();
            let closed = ["\x1b[?1049l", "\x1b[?1047l", "\x1b[?47l"]
                .iter()
                .filter_map(|c| chunk.rfind(c))
                .max();
            let open = match (opened, closed) {
                (Some(o), c) => Some(c.is_none_or(|c| o > c)),
                (None, Some(_)) => Some(false),
                (None, None) => None,
            };
            match open {
                Some(true) if control.full_screen.get().is_none() => control
                    .full_screen
                    .set(Some((std::time::Instant::now(), 0))),
                Some(false) => {
                    control.full_screen.set(None);
                    control.drawn_screen.set(false);
                }
                // A curses screen on the dumb terminal: no full-screen
                // switch, just a screenful of spaces and a menu waiting for
                // a key (Hermes's "Help improve Hermes?", M36).
                None if sandbox::drawn_screen(&chunk) && control.full_screen.get().is_none() => {
                    control
                        .full_screen
                        .set(Some((std::time::Instant::now(), 0)));
                    control.drawn_screen.set(true);
                }
                // Drawn again while it's open: still open.
                None if sandbox::drawn_screen(&chunk) => {}
                // The menu's own text, read apart from the spaces before it
                // (a busy machine splits the writes): still open.
                None if control.drawn_screen.get() && !chunk.contains('\n') => {}
                // Ordinary lines after such a screen: it was closed.
                None if control.drawn_screen.replace(false) => control.full_screen.set(None),
                _ => {}
            }
            text.push_str(&chunk);
            for note in control.notes.take() {
                line(&note);
                output.push_str(&note);
                output.push('\n');
            }
            // New output while a question waits: the installer went on.
            control.moved_on();
            let mut rest = text.as_str();
            while let Some(i) = rest.find('\n') {
                let plain = sandbox::clean_terminal(rest[..i].trim_end_matches('\r'));
                let plain = plain.trim_end();
                line(plain);
                {
                    let recent = &mut pending.borrow_mut().2;
                    recent.push(plain.to_string());
                    if recent.len() > 16 {
                        recent.remove(0);
                    }
                }
                output.push_str(plain);
                output.push('\n');
                rest = &rest[i + 1..];
            }
            pending.borrow_mut().0 = rest.to_string();
            if output.len() > 2_000_000 {
                let cut = output.len() - 1_500_000;
                let cut = (cut..output.len())
                    .find(|i| output.is_char_boundary(*i))
                    .unwrap_or(0);
                output.drain(..cut);
            }
        }
        // What was left unfinished at the end, then Gimbal's own notes (a
        // stopped run's "Still running", M36).
        let last = sandbox::clean_terminal(&pending.borrow().0);
        if !last.trim().is_empty() {
            line(last.trim_end());
            output.push_str(last.trim_end());
            output.push('\n');
        }
        for note in control.notes.take() {
            line(&note);
            output.push_str(&note);
            output.push('\n');
        }
    }
    let _ = child.wait_future().await;
    done.set(true);
    if let Some(id) = ticker.take() {
        id.remove();
    }
    control.child.replace(None);
    match recorder {
        Ok(r) => {
            r.finish().await;
        }
        Err(why) => crate::netrec::save_status(
            &work.watched(),
            gm_core::netrec::Phase::Install,
            &gm_core::sandbox::Network::NotRecorded(why),
        ),
    }
    let ending = if control.timed_out.get() {
        Ending::TimedOut
    } else if control.stopped.get() {
        Ending::Stopped
    } else if child.has_exited() && child.exit_status() == 0 {
        Ending::Finished
    } else if child.has_exited() {
        Ending::Failed(child.exit_status())
    } else {
        Ending::Stopped
    };
    Ok((ending, output))
}

/// The start (or end) of a file a sandbox could write. Never through a link,
/// which could name one of the person's own files, and only an ordinary file:
/// opening a pipe left in its place would wait for ever.
pub(crate) fn read_capped(path: &Path, max: u64, from_end: bool) -> String {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let Ok(mut f) = rustix::fs::open(path, flags, Mode::empty()).map(fs::File::from) else {
        return String::new();
    };
    let Some(len) = f.metadata().ok().filter(|m| m.is_file()).map(|m| m.len()) else {
        return String::new();
    };
    if from_end && len > max {
        use std::io::Seek;
        let _ = f.seek(std::io::SeekFrom::Start(len - max));
    }
    let mut bytes = Vec::new();
    let _ = f.take(max).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A small file a run made at `rel` in its home. Links are followed only
/// where they stay in that home: one leading out would show the person's own
/// file as the run's.
pub(crate) fn read_made(work: &Work, rel: &str) -> String {
    let home = work.home();
    match (fs::canonicalize(&home), fs::canonicalize(home.join(rel))) {
        (Ok(home), Ok(file)) if file.starts_with(&home) => read_capped(&file, 1 << 20, false),
        _ => String::new(),
    }
}

/// Every file, folder and link under `root`, relative to it.
pub(crate) fn walk(root: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        let Ok(read) = fs::read_dir(root.join(&rel)) else {
            continue;
        };
        for e in read.flatten() {
            let rel = rel.join(e.file_name());
            let Ok(meta) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            let path = rel.to_string_lossy().into_owned();
            let kind = if meta.is_symlink() {
                EntryKind::Symlink(fs::read_link(e.path()).map(|t| s(&t)).unwrap_or_default())
            } else if meta.is_dir() {
                todo.push(rel.clone());
                EntryKind::Dir
            } else if meta.is_file() {
                EntryKind::File {
                    size: meta.len(),
                    executable: meta.permissions().mode() & 0o111 != 0,
                }
            } else {
                continue; // sockets, pipes
            };
            out.push(Entry { path, kind });
        }
    }
    out
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// What the run left behind, as the review screen's report.
pub fn collect(work: &Work, places: &Places, ending: Ending, output: &str) -> Report {
    let home = work.home();
    let entries = walk(&home);
    let shell_text = entries
        .iter()
        .filter(|e| sandbox::is_shell_file(&e.path) && matches!(e.kind, EntryKind::File { .. }))
        .map(|e| {
            (
                e.path.clone(),
                read_capped(&home.join(&e.path), 256 * 1024, false),
            )
        })
        .collect();
    let events = read_capped(&work.record().join("events"), 4 << 20, false);
    let trace = read_capped(&work.record().join("trace"), 8 << 20, true);
    let mut captures = Vec::new();
    if let Ok(read) = fs::read_dir(work.record()) {
        for e in read.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("download-") {
                captures.push((name, read_capped(&e.path(), 1 << 20, false)));
            }
        }
    }
    let mut report = sandbox::report(sandbox::Found {
        ending,
        distro: work.distro,
        entries,
        shell_text,
        events: &events,
        trace: &trace,
        captures,
        output,
    });
    // Paths in the home folder read better as ~/...
    let home_str = s(&places.home);
    for l in report
        .looked_for
        .iter_mut()
        .chain(report.stopped_with.iter_mut())
        .chain(report.ran.iter_mut())
    {
        *l = l.replace(&format!("{home_str}/"), "~/");
    }
    // M50 A: what it connected to.
    let (network, connections) =
        crate::netrec::load(&work.watched(), gm_core::netrec::Phase::Install);
    report.network = network;
    report.connections = connections;
    // M48 A1: the programs it asked about that the run's PATH didn't have.
    report.not_found = sandbox::checked_tools(&trace)
        .into_iter()
        .filter(|t| !on_run_path(work, places, t))
        .collect();
    // M48 D1: folders it looked for that the sandbox's home doesn't have
    // and the person's real one does. Only whether they exist: never read.
    report.home_needed = sandbox::home_folders_named(&report.looked_for, &report.stopped_with)
        .into_iter()
        .filter(|rel| {
            let fake = home.join(rel);
            !(fake.exists() || fake.is_symlink()) && places.home.join(rel).exists()
        })
        .map(|rel| format!("~/{rel}"))
        .collect();
    for e in &report.copy {
        let real = places.home.join(&e.path);
        let Ok(meta) = fs::symlink_metadata(&real) else {
            continue;
        };
        let differs = match &e.kind {
            EntryKind::Dir => !meta.is_dir(),
            EntryKind::Symlink(t) => fs::read_link(&real).map(|r| s(&r) != *t).unwrap_or(true),
            EntryKind::File { .. } => !meta.is_file() || !same_file(&home.join(&e.path), &real),
        };
        if differs {
            report.replaces.push(e.path.clone());
        }
    }
    report
}

pub fn read_record(places: &Places) -> Result<HomeApps, String> {
    HomeApps::parse(fs::read_to_string(places.record_path()).ok().as_deref())
}

fn write_record(places: &Places, apps: &HomeApps) -> Result<(), String> {
    fs::create_dir_all(&places.data).map_err(|e| err("couldn't save Gimbal's list", e))?;
    let tmp = places.data.join(".commands.json.new");
    fs::write(&tmp, apps.to_json()).map_err(|e| err("couldn't save Gimbal's list", e))?;
    fs::rename(&tmp, places.record_path()).map_err(|e| err("couldn't save Gimbal's list", e))
}

/// The saved choices (P6c3c). A missing file is an empty list.
pub fn read_choices(places: &Places) -> Result<Choices, String> {
    Choices::parse(fs::read_to_string(places.choices_path()).ok().as_deref())
}

/// Saves the choices: a temporary file, then a rename.
pub fn write_choices(places: &Places, choices: &Choices) -> Result<(), String> {
    let what = "couldn't save your choices";
    fs::create_dir_all(&places.data).map_err(|e| err(what, e))?;
    let tmp = places.data.join(".choices.json.new");
    fs::write(&tmp, choices.to_json()).map_err(|e| err(what, e))?;
    fs::rename(&tmp, places.choices_path()).map_err(|e| err(what, e))
}

/// Today, `YYYY-MM-DD`, as the records write it.
pub fn today() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|d| d.format("%F").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// The names of the menu entries the run made, hidden ones left out
/// (M47: the app's name when it has one).
pub fn menu_names(work: &Work, report: &Report) -> Vec<String> {
    report
        .menu_entries
        .iter()
        .filter_map(|m| homeapps::desktop_name(&read_made(work, m)))
        .collect()
}

/// The record an install goes into (M47): an earlier install of the same
/// link, or one that owns any of the same files, keeps its id, so a new
/// name never makes a second record of the same app. Else the name's slug.
pub fn record_id(places: &Places, command: &str, report: &Report, name: &str) -> String {
    let record = read_record(places).unwrap_or_default();
    earlier_record(&record, command, report)
        .map(|a| a.id.clone())
        .unwrap_or_else(|| homeapps::slug(name))
}

/// The same for a locker (M51): the one this command made before, else a
/// new id. An app copied into the home before M51 keeps its own record.
pub fn locker_id(places: &Places, command: &str, name: &str) -> String {
    if let Some(a) = earlier_locker(places, command) {
        return a.id;
    }
    let record = read_record(places).unwrap_or_default();
    let base = homeapps::slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while record.get(&id).is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Whether this command's app was copied into the home folder before (all
/// were, before M51): it stays that way.
pub fn earlier_copy(places: &Places, command: &str, report: &Report) -> bool {
    earlier_record(&read_record(places).unwrap_or_default(), command, report).is_some()
}

fn earlier_record<'a>(record: &'a HomeApps, command: &str, report: &Report) -> Option<&'a HomeApp> {
    let link = |c: &str| {
        gm_core::command::parse(c)
            .urls
            .first()
            .map(|u| gm_core::command::normalize(u))
    };
    let this = link(command);
    let files: Vec<&str> = report
        .copy
        .iter()
        .filter(|e| !matches!(e.kind, EntryKind::Dir))
        .map(|e| e.path.as_str())
        .collect();
    record
        .apps
        .iter()
        .find(|a| !a.locker && this.is_some() && link(&a.command) == this)
        .or_else(|| {
            record
                .apps
                .iter()
                .filter(|a| !a.locker)
                .find(|a| a.files.iter().any(|f| files.contains(&f.as_str())))
        })
}

/// Gives a recorded app another name (M47). Only the name: its id, which
/// marks its lines in shell files, stays.
pub fn rename(places: &Places, id: &str, name: &str) -> Result<HomeApp, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The name can't be empty.".into());
    }
    let mut record = read_record(places)?;
    let app = record
        .apps
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("“{id}” isn't in Gimbal's list."))?;
    app.name = name.to_string();
    let app = app.clone();
    write_record(places, &record)?;
    if app.locker {
        // Its room's notices say the name too.
        let d = room_dirs(places);
        let room = gm_core::rooms::command_room(&app.id);
        let state = crate::room::State {
            name: app.name.clone(),
            ..crate::room::read_state(&d, &room)
        };
        crate::room::write_state(&d, &room, &state)?;
    }
    Ok(app)
}

/// Copies the reviewed results into the real home and records them.
/// `shell` says which of `report.shell` to add. A failure part-way takes
/// back what was copied.
pub fn install(
    places: &Places,
    work: &Work,
    report: &Report,
    name: &str,
    shell: &[bool],
) -> Result<HomeApp, String> {
    let mut record = read_record(places)?;
    let id = earlier_record(&record, &work.command, report)
        .map(|a| a.id.clone())
        .unwrap_or_else(|| homeapps::slug(name));
    // Check everything first: a folder where a file goes, or the reverse.
    for e in &report.copy {
        let real = places.home.join(&e.path);
        if let Ok(meta) = fs::symlink_metadata(&real) {
            let clash = match e.kind {
                EntryKind::Dir => !meta.is_dir(),
                _ => meta.is_dir(),
            };
            if clash {
                return Err(format!(
                    "~/{} is in the way (a {} is there). Nothing was installed.",
                    e.path,
                    if meta.is_dir() { "folder" } else { "file" }
                ));
            }
        }
    }
    let mut made_dirs: Vec<String> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    let undo = |made_dirs: &[String], files: &[String]| {
        for f in files {
            let _ = fs::remove_file(places.home.join(f));
        }
        for d in made_dirs.iter().rev() {
            let _ = fs::remove_dir(places.home.join(d));
        }
    };
    for e in &report.copy {
        let from = work.home().join(&e.path);
        let to = places.home.join(&e.path);
        let result = match &e.kind {
            EntryKind::Dir => {
                if to.is_dir() {
                    Ok(())
                } else {
                    fs::create_dir(&to).map(|_| made_dirs.push(e.path.clone()))
                }
            }
            EntryKind::Symlink(target) => {
                let _ = fs::remove_file(&to);
                std::os::unix::fs::symlink(target, &to).map(|_| files.push(e.path.clone()))
            }
            EntryKind::File { .. } => {
                let _ = fs::remove_file(&to);
                fs::copy(&from, &to).map(|_| files.push(e.path.clone()))
            }
        };
        if let Err(problem) = result {
            undo(&made_dirs, &files);
            return Err(format!(
                "Couldn't copy ~/{}: {problem}. Nothing was installed.",
                e.path
            ));
        }
    }
    let mut shell_lines = Vec::new();
    for (edit, _) in report
        .shell
        .iter()
        .zip(shell.iter().chain(std::iter::repeat(&false)))
        .filter(|(_, on)| **on)
    {
        let path = places.home.join(&edit.file);
        let created = !path.exists();
        // Folders made for a new shell file (~/.config/fish/conf.d) are
        // Gimbal's too.
        let mut missing = Vec::new();
        let mut parent = std::path::Path::new(&edit.file).parent();
        while let Some(dir) = parent.filter(|d| !d.as_os_str().is_empty()) {
            if !places.home.join(dir).exists() {
                missing.push(dir.to_string_lossy().into_owned());
            }
            parent = dir.parent();
        }
        missing.reverse();
        made_dirs.extend(missing);
        let existing = fs::read_to_string(&path).unwrap_or_default();
        let result = path
            .parent()
            .map(fs::create_dir_all)
            .unwrap_or(Ok(()))
            .and_then(|_| fs::write(&path, homeapps::add_block(&existing, &id, &edit.lines)));
        if let Err(problem) = result {
            undo(&made_dirs, &files);
            return Err(format!("Couldn't change ~/{}: {problem}.", edit.file));
        }
        shell_lines.push(ShellLines {
            file: edit.file.clone(),
            lines: edit.lines.clone(),
            created,
        });
    }
    // A reinstall keeps what the first install recorded too.
    if let Some(old) = record.get(&id) {
        for f in &old.files {
            if !files.contains(f) {
                files.push(f.clone());
            }
        }
        for d in &old.dirs {
            if !made_dirs.contains(d) {
                made_dirs.push(d.clone());
            }
        }
        for sh in &old.shell {
            if !shell_lines.iter().any(|x| x.file == sh.file) {
                shell_lines.push(sh.clone());
            }
        }
    }
    let app = HomeApp {
        id,
        name: name.to_string(),
        command: work.command.clone(),
        installed: today(),
        files,
        dirs: made_dirs,
        shell: shell_lines,
        locker: false,
    };
    record.upsert(app.clone());
    write_record(places, &record)?;
    Ok(app)
}

fn room_dirs(places: &Places) -> crate::room::Dirs {
    crate::room::Dirs {
        home: places.home.clone(),
        state: places.home.join(".local/share/gimbal/rooms"),
        ..crate::room::Dirs::user()
    }
}

/// A command install's room folder (M51 E).
fn locker_dir(places: &Places, id: &str) -> Result<PathBuf, String> {
    let room = gm_core::rooms::command_room(id);
    if !gm_core::rooms::id_ok(&room) {
        return Err("That isn't an app's id.".into());
    }
    Ok(places.home.join(".local/share/gimbal/rooms").join(room))
}

/// The recorded app this command installed before, when it lives in a
/// locker.
pub fn earlier_locker(places: &Places, command: &str) -> Option<HomeApp> {
    let link = |c: &str| {
        gm_core::command::parse(c)
            .urls
            .first()
            .map(|u| gm_core::command::normalize(u))
    };
    let this = link(command);
    read_record(places)
        .ok()?
        .apps
        .into_iter()
        .find(|a| a.locker && (a.command == command || this.is_some() && link(&a.command) == this))
}

/// An update (E8): the installer runs on a copy of the app's locker, so it
/// finds itself installed. A copy that shares the disk's blocks where the
/// drive can.
pub fn seed_from_locker(places: &Places, work: &Work) -> Result<bool, String> {
    let Some(app) = earlier_locker(places, &work.command) else {
        return Ok(false);
    };
    let from = locker_dir(places, &app.id)?.join("home");
    if !from.is_dir() {
        return Ok(false);
    }
    let out = std::process::Command::new("cp")
        .args(["-a", "--reflink=auto", "--"])
        .arg(from.join("."))
        .arg(work.home())
        .output()
        .map_err(|e| err("couldn't copy the app's folder", e))?;
    if out.status.success() {
        Ok(true)
    } else {
        Err(format!(
            "couldn't copy the app's folder: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Installs the reviewed run as a locker (M51 E1): the home it ran in
/// becomes the app's, with a launcher for each command and its menu
/// entries, which start through its room. Nothing else goes in the real
/// home, and no shell file changes.
pub fn install_locker(
    places: &Places,
    work: &Work,
    report: &Report,
    name: &str,
) -> Result<HomeApp, String> {
    let mut record = read_record(places)?;
    let old = earlier_locker(places, &work.command);
    let id = locker_id(places, &work.command, name);
    let room = gm_core::rooms::command_room(&id);
    let dir = locker_dir(places, &id)?;
    let ours = |rel: &str| {
        old.as_ref()
            .is_some_and(|a| a.files.iter().any(|f| f == rel))
    };

    // What goes in the real home, checked before anything moves.
    let home = &places.home;
    let mut write: Vec<(String, String, bool)> = Vec::new();
    for c in &report.shown_commands().0 {
        let rel = format!(".local/bin/{}", c.name);
        if fs::symlink_metadata(home.join(&rel)).is_ok() && !ours(&rel) {
            return Err(format!(
                "~/{rel} is in the way (another command has that name). Nothing was installed."
            ));
        }
        let program = home.join(&c.path).display().to_string();
        write.push((rel, gm_core::lockers::launcher(name, &room, &program), true));
    }
    let locker = dir.join("home");
    for rel in &report.menu_entries {
        if !rel.starts_with(".local/share/applications/") {
            continue;
        }
        if fs::symlink_metadata(home.join(rel)).is_ok() && !ours(rel) {
            return Err(format!("~/{rel} is in the way. Nothing was installed."));
        }
        let text = read_made(work, rel);
        let text = gm_core::rooms::desktop_through_room(&text, &room);
        write.push((
            rel.clone(),
            icons_from_locker(&text, home, &work.home(), &locker),
            false,
        ));
    }

    // The home it ran in becomes the app's.
    let before = dir.join("home.before");
    fs::create_dir_all(&dir)
        .and_then(|()| fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)))
        .map_err(|e| err("couldn't make the app's folder", e))?;
    if before.exists() {
        discard_dir(&before).map_err(|e| err("couldn't clear an old folder", e))?;
    }
    if locker.exists() {
        fs::rename(&locker, &before).map_err(|e| err("couldn't put the old one aside", e))?;
    }
    let back = |made: &[String]| {
        for f in made {
            let _ = fs::remove_file(home.join(f));
        }
        let _ = discard_dir(&locker);
        let _ = fs::rename(&before, &locker);
    };
    let moved = fs::rename(work.home(), &locker).or_else(|_| copy_tree(&work.home(), &locker));
    if let Err(e) = moved {
        back(&[]);
        return Err(format!(
            "Couldn't make the app's folder: {e}. Nothing was installed."
        ));
    }
    let mut made_dirs = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for (rel, text, runs) in &write {
        let to = home.join(rel);
        let mut missing = Vec::new();
        let mut parent = Path::new(rel).parent();
        while let Some(d) = parent.filter(|d| !d.as_os_str().is_empty()) {
            if !home.join(d).exists() {
                missing.push(d.to_string_lossy().into_owned());
            }
            parent = d.parent();
        }
        missing.reverse();
        let done = to
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                let _ = fs::remove_file(&to);
                fs::write(&to, text)
            })
            .and_then(|()| {
                fs::set_permissions(
                    &to,
                    fs::Permissions::from_mode(if *runs { 0o755 } else { 0o644 }),
                )
            });
        made_dirs.extend(missing);
        if let Err(e) = done {
            back(&files);
            return Err(format!(
                "Couldn't write ~/{rel}: {e}. Nothing was installed."
            ));
        }
        files.push(rel.clone());
    }
    if let Some(o) = &old {
        for f in o.files.iter().filter(|f| !files.contains(f)) {
            let _ = fs::remove_file(home.join(f));
        }
        made_dirs.extend(
            o.dirs
                .iter()
                .filter(|d| !made_dirs.contains(d))
                .cloned()
                .collect::<Vec<_>>(),
        );
    }
    let (path, env) = gm_core::lockers::launch_settings(report, &home.display().to_string());
    let d = room_dirs(places);
    let state = crate::room::State {
        name: name.to_string(),
        path,
        env,
        ..crate::room::read_state(&d, &room)
    };
    if let Err(e) = crate::room::write_state(&d, &room, &state) {
        back(&files);
        return Err(e);
    }
    let _ = discard_dir(&before);
    let app = HomeApp {
        id,
        name: name.to_string(),
        command: work.command.clone(),
        installed: today(),
        files,
        dirs: made_dirs,
        shell: Vec::new(),
        locker: true,
    };
    record.upsert(app.clone());
    write_record(places, &record)?;
    Ok(app)
}

/// A menu entry's icon, which now lives in the locker, by its full path.
fn icons_from_locker(text: &str, home: &Path, ran_in: &Path, locker: &Path) -> String {
    let mut out = String::new();
    for l in text.lines() {
        let icon = l.strip_prefix("Icon=").map(str::trim).and_then(|i| {
            let rel = match Path::new(i).strip_prefix(home) {
                Ok(r) => r.to_path_buf(),
                Err(_) if i.contains('/') || i.is_empty() => return None,
                Err(_) => {
                    let mut found: Vec<PathBuf> = walk(&ran_in.join(".local/share/icons"))
                        .into_iter()
                        .map(|e| PathBuf::from(e.path))
                        .filter(|p| p.file_stem().is_some_and(|s| s == i))
                        .collect();
                    // The largest: 512x512 sorts after 48x48 by number.
                    found.sort_by_key(|p| {
                        p.components()
                            .filter_map(|c| {
                                c.as_os_str()
                                    .to_str()?
                                    .split('x')
                                    .next()?
                                    .parse::<u32>()
                                    .ok()
                            })
                            .max()
                            .unwrap_or(0)
                    });
                    Path::new(".local/share/icons").join(found.pop()?)
                }
            };
            ran_in.join(&rel).exists().then(|| locker.join(rel))
        });
        match icon {
            Some(p) => out.push_str(&format!("Icon={}", p.display())),
            None => out.push_str(l),
        }
        out.push('\n');
    }
    out
}

/// Deletes exactly the files an app was recorded with, its folders when
/// they're empty, and its lines in shell files.
pub fn remove(places: &Places, id: &str) -> Result<HomeApp, String> {
    // M50 F1: its screener result goes with it.
    crate::screened::forget(
        &crate::screened::path(&places.data),
        &gm_core::screen::key(gm_core::screen::Kind::Command, id),
    );
    let mut record = read_record(places)?;
    let app = record
        .remove(id)
        .ok_or_else(|| format!("“{id}” isn't in Gimbal's list."))?;
    if app.locker {
        let dir = locker_dir(places, &app.id)?;
        if dir.exists() {
            discard_dir(&dir).map_err(|e| err("couldn't delete its folder", e))?;
        }
    }
    for f in &app.files {
        let p = places.home.join(f);
        if fs::symlink_metadata(&p).is_ok_and(|m| !m.is_dir()) {
            fs::remove_file(&p).map_err(|e| err(&format!("couldn't delete ~/{f}"), e))?;
        }
    }
    for sh in &app.shell {
        let p = places.home.join(&sh.file);
        if let Ok(text) = fs::read_to_string(&p) {
            let without = homeapps::remove_block(&text, &app.id);
            if sh.created && without.trim().is_empty() {
                fs::remove_file(&p)
                    .map_err(|e| err(&format!("couldn't delete ~/{}", sh.file), e))?;
            } else if without != text {
                fs::write(&p, without)
                    .map_err(|e| err(&format!("couldn't change ~/{}", sh.file), e))?;
            }
        }
    }
    // After the shell files: one Gimbal made may be the last thing in a
    // folder it made.
    let mut dirs = app.dirs.clone();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.matches('/').count()));
    for d in dirs {
        let _ = fs::remove_dir(places.home.join(d));
    }
    write_record(places, &record)?;
    Ok(app)
}

/// Menu entries in `~/.local/share/applications` that Gimbal didn't
/// install: (name, file name).
pub fn found_in_home(places: &Places, record: &HomeApps) -> Vec<(String, String)> {
    let dir = places.home.join(".local/share/applications");
    let mut out = Vec::new();
    let Ok(read) = fs::read_dir(&dir) else {
        return out;
    };
    for e in read.flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        if !file.ends_with(".desktop") || record.owns(&format!(".local/share/applications/{file}"))
        {
            continue;
        }
        if let Ok(text) = fs::read_to_string(e.path())
            && let Some(name) = homeapps::desktop_name(&text)
        {
            out.push((name, file));
        }
    }
    out.sort();
    out
}

/// Deletes a run's folder. Scripts leave read-only folders behind (Go's
/// module cache does), so those are made writable first.
fn discard_dir(dir: &Path) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        if let Ok(meta) = fs::symlink_metadata(&d)
            && meta.is_dir()
        {
            let _ = fs::set_permissions(&d, fs::Permissions::from_mode(0o700));
            if let Ok(read) = fs::read_dir(&d) {
                todo.extend(read.flatten().map(|e| e.path()));
            }
        }
    }
    fs::remove_dir_all(dir)
}

/// Deletes a finished run (after Install, Cancel or a new run).
pub fn discard(places: &Places, work: &Work) {
    if work.dir.starts_with(places.cache.join("sandbox")) {
        let _ = discard_dir(&work.dir);
    }
}

/// A run that didn't finish: its installer's own `*.log` files written
/// during the run (M42 B1, gm-core's `failed_run::pick`), copied into
/// `dest` with the home folder written as `~`, before the sandbox is
/// deleted. Returns each saved file's path and text, newest first.
pub fn keep_logs(work: &Work, places: &Places, dest: &Path) -> Vec<(PathBuf, String)> {
    use gm_core::failed_run;
    let home = work.home();
    let files: Vec<failed_run::LogFile> = walk(&home)
        .into_iter()
        .filter_map(|e| match e.kind {
            EntryKind::File { size, .. } if failed_run::is_log(&e.path) => {
                let modified = fs::metadata(home.join(&e.path))
                    .and_then(|m| m.modified())
                    .ok()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_secs();
                Some(failed_run::LogFile {
                    path: e.path,
                    size,
                    modified,
                })
            }
            _ => None,
        })
        .collect();
    let mut saved = Vec::new();
    for keep in failed_run::pick(files, work.started) {
        let src = home.join(&keep.path);
        let size = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
        let raw = read_capped(&src, keep.bytes, true);
        let text = failed_run::tidy(&raw, &s(&places.home), size > keep.bytes);
        let mut name = failed_run::saved_name(&keep.path);
        while saved
            .iter()
            .any(|(p, _): &(PathBuf, String)| p.ends_with(&name))
        {
            name.insert(0, '_');
        }
        let path = dest.join(&name);
        let header = format!(
            "From ~/{}{}\n\n",
            keep.path,
            if size > keep.bytes {
                format!(" (its last {})", gm_core::sandbox::human_size(keep.bytes))
            } else {
                String::new()
            }
        );
        if fs::create_dir_all(dest)
            .and_then(|()| fs::write(&path, format!("{header}{text}")))
            .is_ok()
        {
            saved.push((path, text));
        }
    }
    saved
}

/// The UI tests' stand-in for a run: `fixture/home` becomes the fake home
/// and `fixture/events` and `fixture/trace` the record.
pub fn fake_run(work: &Work, fixture: &Path) -> Result<String, String> {
    copy_tree(&fixture.join("home"), &work.home()).map_err(|e| err("fake run", e))?;
    for f in ["events", "trace"] {
        if let Ok(text) = fs::read_to_string(fixture.join(f)) {
            fs::write(work.record().join(f), text).map_err(|e| err("fake run", e))?;
        }
    }
    Ok(fs::read_to_string(fixture.join("output")).unwrap_or_default())
}

/// Copies a project folder into the sandbox's home at `rel` (M50 G2: a
/// folder with unpublished changes runs its installer from this copy; the
/// real folder is never shown to the sandbox).
pub fn copy_into_home(work: &Work, from: &Path, rel: &str) -> Result<(), String> {
    let to = work.home().join(rel);
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| err("couldn't copy the folder", e))?;
    }
    copy_tree(from, &to).map_err(|e| err("couldn't copy the folder", e))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let meta = fs::symlink_metadata(&src)?;
        // A link that's there already is replaced, never written through.
        if !meta.is_dir() && fs::symlink_metadata(&dst).is_ok_and(|m| m.is_symlink()) {
            fs::remove_file(&dst)?;
        }
        if meta.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&src)?, &dst)?;
        } else if meta.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real-sandbox tests take turns on GLib's default main context:
    /// one thread at a time may run it, and the subprocess and its
    /// questions' timers need it.
    static REAL_RUNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn run_here(
        work: &Work,
        places: &Places,
        control: Rc<Control>,
    ) -> Result<(Ending, String), String> {
        let _turn = REAL_RUNS.lock().unwrap_or_else(|e| e.into_inner());
        glib::MainContext::default().block_on(run(work, places, control, |_| {}))
    }

    /// The same, with how long the run itself took: the wait for the
    /// other real-sandbox tests' turns isn't counted.
    fn run_here_timed(
        work: &Work,
        places: &Places,
        control: Rc<Control>,
    ) -> (Result<(Ending, String), String>, Duration) {
        let _turn = REAL_RUNS.lock().unwrap_or_else(|e| e.into_inner());
        let started = std::time::Instant::now();
        let r = glib::MainContext::default().block_on(run(work, places, control, |_| {}));
        (r, started.elapsed())
    }

    fn scratch(name: &str) -> PathBuf {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch")
            .join(format!("sandbox-{name}"));
        let _ = discard_dir(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn places(root: &Path) -> Places {
        let p = Places {
            home: root.join("realhome"),
            data: root.join("data"),
            cache: root.join("cache"),
        };
        fs::create_dir_all(&p.home).unwrap();
        p
    }

    /// M51 E: the home it ran in becomes the app's; only launchers and
    /// menu entries go in the real one; Remove takes all of it.
    #[test]
    fn a_locker_is_installed_updated_and_removed() {
        let dir = std::env::temp_dir().join(format!("gm-locker-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let places = Places {
            home: dir.join("home"),
            data: dir.join("home/.local/share/gimbal-manager"),
            cache: dir.join("home/.cache/gimbal-manager"),
        };
        fs::create_dir_all(&places.home).unwrap();
        fs::write(places.home.join(".bashrc"), "mine\n").unwrap();
        let cmd = "curl -fsSL https://peng.example/install.sh | sh";
        let run = |text: &str| {
            let w = prepare(&places, cmd, Distro::ThisSystem).unwrap();
            let seeded = seed_from_locker(&places, &w).unwrap();
            let h = w.home();
            fs::create_dir_all(h.join(".peng/bin")).unwrap();
            fs::create_dir_all(h.join(".local/share/applications")).unwrap();
            fs::create_dir_all(h.join(".local/share/icons/hicolor/48x48/apps")).unwrap();
            write_exec(&h.join(".peng/bin/peng"), text).unwrap();
            fs::write(
                h.join(".local/share/icons/hicolor/48x48/apps/peng.png"),
                "png",
            )
            .unwrap();
            fs::write(
                h.join(".local/share/applications/peng.desktop"),
                "[Desktop Entry]\nName=PengVIn\nExec=peng gui %U\nIcon=peng\n",
            )
            .unwrap();
            fs::write(h.join(".bashrc"), "export PATH=\"$HOME/.peng/bin:$PATH\"\n").unwrap();
            let r = collect(&w, &places, Ending::Finished, "");
            (w, r, seeded)
        };
        let (w, r, seeded) = run("v1");
        assert!(!seeded);
        let app = install_locker(&places, &w, &r, "PengVIn").unwrap();
        assert!(app.locker && !w.home().exists(), "moved, not copied");
        let room = dir.join("home/.local/share/gimbal/rooms/command-pengvin");
        assert_eq!(
            fs::read_to_string(room.join("home/.peng/bin/peng")).unwrap(),
            "v1"
        );
        let start = fs::read_to_string(places.home.join(".local/bin/peng")).unwrap();
        assert!(
            start.contains("gimbal-room run command-pengvin -- "),
            "{start}"
        );
        let menu =
            fs::read_to_string(places.home.join(".local/share/applications/peng.desktop")).unwrap();
        assert!(
            menu.contains("gimbal-room run command-pengvin -- peng gui %U"),
            "{menu}"
        );
        assert!(
            menu.contains(&format!("Icon={}/home/.local/share/icons", room.display())),
            "{menu}"
        );
        assert_eq!(
            fs::read_to_string(places.home.join(".bashrc")).unwrap(),
            "mine\n"
        );
        assert!(!places.home.join(".peng").exists());
        let notes = fs::read_to_string(room.join("room.json")).unwrap();
        assert!(notes.contains(".peng/bin"), "{notes}");
        // What the app saved is there for the update, and after it.
        fs::write(room.join("home/.peng/settings"), "kept").unwrap();
        let (w, r, seeded) = run("v2");
        assert!(seeded && w.home().join(".peng/settings").exists());
        let app = install_locker(&places, &w, &r, "PengVIn").unwrap();
        assert_eq!(app.id, "pengvin");
        assert_eq!(
            fs::read_to_string(room.join("home/.peng/bin/peng")).unwrap(),
            "v2"
        );
        assert_eq!(
            fs::read_to_string(room.join("home/.peng/settings")).unwrap(),
            "kept"
        );
        assert!(!room.join("home.before").exists());
        // A name that's taken stops it before anything changes.
        fs::write(places.home.join(".local/bin/peng"), "someone else's").unwrap();
        let mut rec = read_record(&places).unwrap();
        rec.apps[0].files.clear();
        write_record(&places, &rec).unwrap();
        let (w, r, _) = run("v3");
        assert!(
            install_locker(&places, &w, &r, "PengVIn")
                .unwrap_err()
                .contains("in the way")
        );
        assert_eq!(
            fs::read_to_string(room.join("home/.peng/bin/peng")).unwrap(),
            "v2"
        );
        discard(&places, &w);
        remove(&places, "pengvin").unwrap();
        assert!(!room.exists());
        assert_eq!(
            fs::read_to_string(places.home.join(".local/bin/peng")).unwrap(),
            "someone else's"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_choices_are_written_whole_and_read_back() {
        use gm_core::choices::{Choice, Kind, Pick};
        let root = scratch("choices");
        let p = places(&root);
        assert!(read_choices(&p).unwrap().is_empty(), "no file yet");
        let mut c = Choices::default();
        c.upsert(Choice {
            line: "sudo apt-get install -y libvips42".into(),
            picks: vec![Pick::new(Kind::Library, "vips")],
            from: "demo.example/install.sh".into(),
            saved: today(),
        });
        write_choices(&p, &c).unwrap();
        assert_eq!(read_choices(&p).unwrap(), c);
        assert!(!p.data.join(".choices.json.new").exists());
        assert_eq!(today().len(), 10);
        fs::write(p.choices_path(), "{").unwrap();
        assert!(read_choices(&p).unwrap_err().contains("can't be read"));
        let _ = discard_dir(&root);
    }

    /// An installer's questions reach the caller and its answers reach the
    /// installer through the sandbox's own terminal (P6d A1-A4).
    #[test]
    fn an_installers_questions_are_answered_through_its_own_terminal() {
        let root = scratch("questions");
        let places = places(&root);
        let script = r#"
printf 'Install demo to ~/.demo? [y/N] '
read -r yn </dev/tty
echo "got $yn"
read -r -s -p "Enter your password: " pw </dev/tty
echo
[ "$pw" = hunter2 ] && echo "password ok"
printf 'Pick one:\n1) small\n2) big\n>'
read -r n </dev/tty
echo "picked $n"
echo "demo is not in your PATH. Add it automatically? (Y/n)"
read -r add </dev/tty
echo "add=$add"
echo done
"#;
        let command = format!("bash -c {}", sandbox::shell_words(&[script.to_string()]));
        let work = prepare(&places, &command, Distro::ThisSystem).unwrap();
        let probe = std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status();
        if !probe.is_ok_and(|s| s.success()) || system_program("script").is_none() {
            eprintln!("skipped: bubblewrap or script can't run here");
            return;
        }
        let control: Rc<Control> = Rc::default();
        let asked: Rc<RefCell<Vec<sandbox::Question>>> = Rc::default();
        {
            let c = Rc::downgrade(&control);
            let asked = asked.clone();
            control.on_question(move |q| {
                let (Some(q), Some(c)) = (q, c.upgrade()) else {
                    return;
                };
                asked.borrow_mut().push(q.clone());
                let reply = if q.yes_no.is_some() {
                    "y"
                } else if q.secret {
                    "hunter2"
                } else {
                    "2"
                };
                // Answer later, as a person would.
                let reply = reply.to_string();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || c.answer(&reply));
            });
        }
        let (r, took) = run_here_timed(&work, &places, control.clone());
        let (ending, output) = r.unwrap();
        assert_eq!(ending, Ending::Finished, "{output}");
        assert!(took < Duration::from_secs(30), "{took:?}");
        assert!(output.contains("got y"), "{output}");
        assert!(output.contains("password ok"), "{output}");
        assert!(output.contains("picked 2"), "{output}");
        // A prompt that ended its line (flyctl's) is still asked.
        assert!(output.contains("add=y"), "{output}");
        assert!(
            !output.contains("hunter2"),
            "the password never shows: {output}"
        );
        let asked = asked.borrow();
        assert_eq!(asked.len(), 4, "{asked:?}");
        assert_eq!(asked[0].yes_no, Some(Some(false)));
        assert!(asked[1].secret);
        assert_eq!(asked[2].text, ">");
        assert_eq!(asked[3].yes_no, Some(Some(true)));
        let answers = control.answers();
        assert_eq!(answers.len(), 4);
        assert_eq!(answers[0].answer, "y");
        assert!(answers[1].secret && answers[1].answer.is_empty());
        assert_eq!(answers[2].answer, "2");
        discard(&places, &work);
        let _ = discard_dir(&root);
    }

    /// Time spent waiting for an answer doesn't count toward the time
    /// limit; time spent working does (P6d A5).
    #[test]
    fn waiting_for_an_answer_doesnt_count_toward_the_time_limit() {
        if !std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status()
            .is_ok_and(|s| s.success())
            || system_program("script").is_none()
        {
            eprintln!("skipped: bubblewrap or script can't run here");
            return;
        }
        let go = |script: &str, wait_ms: u64| {
            let root = scratch(&format!("limit-{wait_ms}"));
            let places = places(&root);
            let command = format!("bash -c {}", sandbox::shell_words(&[script.to_string()]));
            let work = prepare(&places, &command, Distro::ThisSystem).unwrap();
            let control: Rc<Control> = Rc::default();
            control.set_time_limit(Duration::from_secs(3));
            let c = Rc::downgrade(&control);
            control.on_question(move |q| {
                if q.is_some() {
                    let c = c.clone();
                    glib::timeout_add_local_once(Duration::from_millis(wait_ms), move || {
                        if let Some(c) = c.upgrade() {
                            c.answer("y");
                        }
                    });
                }
            });
            let (ending, _) = run_here(&work, &places, control).unwrap();
            discard(&places, &work);
            let _ = discard_dir(&root);
            ending
        };
        // A 5-second wait for the answer, with a 3-second limit: finishes.
        assert_eq!(
            go("printf 'Go on? [y/N] '; read -r a </dev/tty; echo $a", 5000),
            Ending::Finished
        );
        // 5 seconds of work: stopped by the limit.
        assert_eq!(go("sleep 5; echo late", 0), Ending::TimedOut);
    }

    /// A stopped run's log keeps the questions asked, their answers, what
    /// was still running and the last commands (M36: Kyle's Hermes log
    /// couldn't say where it stopped).
    #[test]
    fn a_stopped_runs_log_says_what_it_was_doing() {
        if !std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status()
            .is_ok_and(|s| s.success())
            || system_program("script").is_none()
        {
            eprintln!("skipped: bubblewrap or script can't run here");
            return;
        }
        let root = scratch("stopped-log");
        let places = places(&root);
        let script = "printf 'Pick a colour: '; read -r a </dev/tty; echo got $a; sleep 30";
        let command = format!("bash -c {}", sandbox::shell_words(&[script.to_string()]));
        let work = prepare(&places, &command, Distro::ThisSystem).unwrap();
        let control: Rc<Control> = Rc::default();
        control.set_time_limit(Duration::from_secs(3));
        let c = Rc::downgrade(&control);
        control.on_question(move |q| {
            if q.is_some()
                && let Some(c) = c.upgrade()
            {
                c.answer("blue");
            }
        });
        let (ending, output) = run_here(&work, &places, control).unwrap();
        discard(&places, &work);
        let _ = discard_dir(&root);
        assert_eq!(ending, Ending::TimedOut);
        for want in [
            "(Gimbal Manager asked you: Pick a colour:)",
            "(You answered: blue)",
            "got blue",
            "(Still running when it was stopped:)",
            "(The last commands it ran:)",
            "+ sleep 30",
        ] {
            assert!(output.contains(want), "{want:?} in:\n{output}");
        }
        assert!(
            output
                .lines()
                .any(|l| l.starts_with("  ") && l.ends_with("sleep 30") && !l.contains('+')),
            "sleep among the programs still running:\n{output}"
        );
    }

    /// A curses menu on the dumb terminal (a screenful of spaces, then a
    /// key read) is closed like a full-screen one (M36: Hermes's "Help
    /// improve Hermes?" waited for a key with nothing on show).
    #[test]
    fn a_menu_drawn_on_the_dumb_terminal_is_closed() {
        if !std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status()
            .is_ok_and(|s| s.success())
            || system_program("script").is_none()
        {
            eprintln!("skipped: bubblewrap or script can't run here");
            return;
        }
        let root = scratch("drawn-menu");
        let places = places(&root);
        let script = "printf '%1920s' ''; printf 'Help improve?  -> No thanks'; IFS= read -rsn1 k </dev/tty; echo; echo done";
        let command = format!("bash -c {}", sandbox::shell_words(&[script.to_string()]));
        let work = prepare(&places, &command, Distro::ThisSystem).unwrap();
        let control: Rc<Control> = Rc::default();
        control.set_time_limit(Duration::from_secs(20));
        let (ending, output) = run_here(&work, &places, control).unwrap();
        discard(&places, &work);
        let _ = discard_dir(&root);
        assert_eq!(ending, Ending::Finished, "{output}");
        assert!(output.contains("so it was closed"), "{output}");
        assert!(output.contains("done"), "{output}");
    }

    /// The same menu with its text written apart from the spaces, as a busy
    /// machine reads them: the text is part of the screen, not a sign it
    /// closed (it timed out under load before r3).
    #[test]
    fn a_menu_drawn_in_two_writes_is_closed() {
        if !std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status()
            .is_ok_and(|s| s.success())
            || system_program("script").is_none()
        {
            eprintln!("skipped: bubblewrap or script can't run here");
            return;
        }
        let root = scratch("drawn-menu-split");
        let places = places(&root);
        let script = "printf '%1920s' ''; sleep 0.3; printf 'Help improve?  -> No thanks'; IFS= read -rsn1 k </dev/tty; echo; echo done";
        let command = format!("bash -c {}", sandbox::shell_words(&[script.to_string()]));
        let work = prepare(&places, &command, Distro::ThisSystem).unwrap();
        let control: Rc<Control> = Rc::default();
        control.set_time_limit(Duration::from_secs(20));
        let (ending, output) = run_here(&work, &places, control).unwrap();
        discard(&places, &work);
        let _ = discard_dir(&root);
        assert_eq!(ending, Ending::Finished, "{output}");
        assert!(output.contains("so it was closed"), "{output}");
        assert!(output.contains("done"), "{output}");
    }

    /// A script piped into `sudo bash` runs with the fake sudo (P6d B):
    /// what needs root is recorded and acts as if it worked; the rest runs.
    #[test]
    fn a_full_screen_screen_is_closed() {
        let root = scratch("full-screen");
        let places = places(&root);
        // Like atuin's setup: a full-screen screen waiting for keys. The
        // second ignores Escape and `q`.
        let script = r#"
printf '\033[?1049hsetup screen'
IFS= read -rsn1 k </dev/tty
printf '\033[?1049l'
[ "$k" = $'\033' ] && echo "closed with escape"
printf '\033[?1049hstubborn'
while :; do IFS= read -rsn1 k </dev/tty; [ "$k" = $'\003' ] && break; done
printf '\033[?1049l'
echo "closed with ctrl-c"
"#;
        let command = format!("bash -c {}", sandbox::shell_words(&[script.to_string()]));
        let work = prepare(&places, &command, Distro::ThisSystem).unwrap();
        let probe = std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status();
        if !probe.is_ok_and(|s| s.success()) || system_program("script").is_none() {
            eprintln!("skipped: bubblewrap or script can't run here");
            return;
        }
        let (ending, output) = run_here(&work, &places, Rc::default()).unwrap();
        assert!(output.contains("closed with escape"), "{output}");
        assert!(
            output.contains("can't show the installer's full-screen screen"),
            "{output}"
        );
        // Ctrl+C reaches the read as a key here (raw read); either way
        // the run ends without waiting out the time limit.
        assert_ne!(ending, Ending::TimedOut, "{output}");
        discard(&places, &work);
        let _ = discard_dir(&root);
    }

    #[test]
    fn a_script_piped_into_sudo_bash_runs_as_fake_root() {
        let root = scratch("sudo-bash");
        let places = places(&root);
        let inner = r#"set -e
echo "inside uid=$(id -u) user=$(whoami) id=$(id -un)"
apt-get install -y nodejs
install -m755 /etc/hostname /usr/local/bin/demo
install -d /opt/demo
mkdir -p /etc/demo.d
printf 'deb x\n' | tee /etc/apt/sources.list.d/demo.list >/dev/null
printf 'data' | tar -xf - -C /
printf 'key' | gpg --dearmor -o /usr/share/keyrings/demo.gpg
systemctl enable demo
cp /etc/hostname /tmp/ok-tmp
mkdir -p "$HOME/.demo-root"
echo inside-home > "$HOME/.demo-root/f"
echo "root script done"
"#;
        // Outside it: plain `sudo` file commands for root act as if they
        // worked (Tailscale's, Ollama's), and `sudo sh -c '…'` stays one
        // line (Docker's redirection).
        let script = format!(
            "set -e\nprintf '%s' {} | sudo -E bash -\necho \"outside uid=$(id -u)\"\n\
             sudo mkdir -p --mode=0755 /usr/share/keyrings\n\
             sudo install -o0 -g0 -m755 -d /bin\n\
             echo k | sudo tee /usr/share/keyrings/k.gpg >/dev/null\n\
             sudo sh -c 'echo deb y > /etc/apt/sources.list.d/y.list'\n\
             [ \"$(sudo id -u)\" = 0 ] && echo \"sudo id ok\"\n\
             echo \"outside done\"\n",
            sandbox::shell_words(&[inner.to_string()])
        );
        let command = format!("bash -c {}", sandbox::shell_words(&[script]));
        let work = prepare(&places, &command, Distro::Ubuntu).unwrap();
        let probe = std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status();
        if !probe.is_ok_and(|s| s.success()) {
            eprintln!("skipped: bubblewrap can't run here");
            return;
        }
        let (ending, output) = run_here(&work, &places, Rc::default()).unwrap();
        assert_eq!(ending, Ending::Finished, "{output}");
        assert!(
            output.contains("inside uid=0 user=root id=root"),
            "{output}"
        );
        assert!(output.contains("root script done"), "{output}");
        assert!(!output.contains("outside uid=0"), "{output}");
        assert!(output.contains("sudo id ok"), "{output}");
        assert!(output.contains("outside done"), "{output}");
        let report = collect(&work, &places, ending, &output);
        assert_eq!(
            report.system_lines,
            [
                "apt-get install -y nodejs",
                "install -m755 /etc/hostname /usr/local/bin/demo",
                "install -d /opt/demo",
                "mkdir -p /etc/demo.d",
                "tee /etc/apt/sources.list.d/demo.list",
                "tar -xf - -C /",
                "gpg --dearmor -o /usr/share/keyrings/demo.gpg",
                "systemctl enable demo",
                "sudo mkdir -p --mode=0755 /usr/share/keyrings",
                "sudo install -o0 -g0 -m755 -d /bin",
                "sudo tee /usr/share/keyrings/k.gpg",
                "sudo sh -c 'echo deb y > /etc/apt/sources.list.d/y.list'",
            ],
            "{output}"
        );
        assert!(
            report.copy.iter().any(|e| e.path == ".demo-root/f"),
            "a write inside the home folder really happened"
        );
        discard(&places, &work);
        let _ = discard_dir(&root);
    }

    /// The real thing, when this computer allows bubblewrap sandboxes.
    #[test]
    fn a_real_run_records_and_installs_exactly() {
        let root = scratch("real");
        let places = places(&root);
        fs::write(places.home.join(".bashrc"), "alias ll='ls -l'\n").unwrap();
        fs::write(places.home.join("secret.txt"), "private").unwrap();
        // No .zshrc in the real home: the script makes one in the sandbox.
        let script = r#"
set -e
. /etc/os-release
echo "id=$ID"
uname -m >/dev/null
command -v apt-get >/dev/null || echo "no apt-get"
apt-get -v | head -1
for i in 1 2 3 4 5 6 7 8; do curl -fsS file:///etc/hostname | sudo tee /etc/gimbal-race-$i >/dev/null & done; wait
ls ~/secret.txt 2>/dev/null && echo LEAK || echo "home is empty"
case ":$PATH:" in *":$HOME/.local/bin:"*) [ -d ~/.local/bin ] && [ -w ~/.local/bin ] && echo "local bin ready" ;; esac
ls /home 2>/dev/null | grep -v "$(basename "$HOME")" | head -1
sudo apt-get install -y fzf
systemctl --user enable demo.service
mkdir -p ~/.demo/bin ~/.local/bin ~/.cache/demo
printf '#!/bin/sh\necho demo\n' > ~/.demo/bin/demo
chmod +x ~/.demo/bin/demo
ln -sf ~/.demo/bin/demo ~/.local/bin/demo
echo junk > ~/.cache/demo/x
[ -f ~/.bashrc ] && echo 'export PATH="$HOME/.demo/bin:$PATH"' >> ~/.bashrc
echo 'path+=("$HOME/.demo/bin")' >> ~/.zshrc
mkdir -p ~/.config/fish/conf.d && echo 'fish_add_path ~/.demo/bin' > ~/.config/fish/conf.d/demo.fish
touch /usr/gimbal-test 2>&1 || true
nosuchtool --version || true
curl -fsS file:///etc/hostname -o ~/.demo/host
"#;
        let command = format!("bash -c {}", sandbox::shell_words(&[script.to_string()]));
        let work = prepare(&places, &command, Distro::Ubuntu).unwrap();
        // Bubblewrap needs unprivileged user namespaces; skip where the
        // computer has them turned off.
        let probe = std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status();
        if !probe.is_ok_and(|s| s.success()) {
            eprintln!("skipped: bubblewrap can't run here");
            return;
        }
        let (ending, output) = run_here(&work, &places, Rc::default()).unwrap();
        assert_eq!(ending, Ending::Finished, "{output}");
        assert!(output.contains("id=ubuntu"), "{output}");
        assert!(output.contains("apt 2.7.14 (amd64)"), "{output}");
        assert!(output.contains("home is empty"), "{output}");
        assert!(output.contains("local bin ready"), "{output}");
        assert!(!output.contains("LEAK"));
        let report = collect(&work, &places, ending, &output);
        assert!(
            report
                .looked_for
                .iter()
                .any(|l| l.contains("/etc/os-release")),
            "{:?}",
            report.looked_for
        );
        assert!(report.looked_for.iter().any(|l| l.contains("uname")));
        // Eight `curl | sudo tee` at once: every record arrives whole.
        let (race, rest): (Vec<&String>, Vec<&String>) = report
            .system_lines
            .iter()
            .partition(|l| l.contains("gimbal-race"));
        assert_eq!(race.len(), 8, "{:?}", report.system_lines);
        assert_eq!(
            rest,
            [
                "sudo apt-get install -y fzf",
                "systemctl --user enable demo.service"
            ]
        );
        assert_eq!(report.missing, ["nosuchtool"]);
        assert_eq!(report.outside.len(), 1, "{output}");
        let names: Vec<&str> = report.commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["demo", "demo"]);
        assert_eq!(report.temporary, 1);
        assert_eq!(report.shell.len(), 3);
        assert_eq!(report.shell[0].file, ".bashrc");
        assert_eq!(report.shell[1].file, ".config/fish/conf.d/demo.fish");
        assert_eq!(report.shell[2].file, ".zshrc");
        assert_eq!(
            report.shell[0].lines,
            ["export PATH=\"$HOME/.demo/bin:$PATH\""]
        );
        assert!(report.downloads.is_empty()); // file:// isn't a web link

        // Install: the files, the shell block; nothing else.
        let app = install(&places, &work, &report, "demo", &[true, true, true]).unwrap();
        assert!(places.home.join(".zshrc").is_file());
        discard(&places, &work);
        assert!(!work.dir.exists());
        let demo = places.home.join(".demo/bin/demo");
        assert!(demo.is_file());
        assert_eq!(
            fs::read_link(places.home.join(".local/bin/demo")).unwrap(),
            demo
        );
        assert!(!places.home.join(".cache").exists());
        let rc = fs::read_to_string(places.home.join(".bashrc")).unwrap();
        assert!(rc.starts_with("alias ll='ls -l'\n") && rc.contains(".demo/bin"));
        assert_eq!(
            read_record(&places).unwrap().apps,
            std::slice::from_ref(&app)
        );

        // Remove: exactly those, and the lines.
        fs::write(places.home.join(".demo/mine.txt"), "made later").unwrap();
        remove(&places, &app.id).unwrap();
        assert!(!demo.exists());
        assert!(!places.home.join(".local/bin/demo").exists());
        assert!(places.home.join(".demo/mine.txt").exists());
        assert_eq!(
            fs::read_to_string(places.home.join(".bashrc")).unwrap(),
            "alias ll='ls -l'\n"
        );
        assert!(!places.home.join(".zshrc").exists(), "Gimbal made it");
        assert!(!places.home.join(".config").exists(), "and these folders");
        assert!(places.home.join("secret.txt").exists());
        assert!(read_record(&places).unwrap().apps.is_empty());
    }

    fn can_sandbox() -> bool {
        let yes = std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status()
            .is_ok_and(|s| s.success());
        if !yes {
            eprintln!("skipped: bubblewrap can't run here");
        }
        yes
    }

    /// A script that knows Gimbal's sandbox and turns its record against it:
    /// links to the person's files where Gimbal Manager reads and writes, and
    /// a pipe that would keep it waiting.
    #[test]
    fn a_script_cant_reach_out_through_the_record_folder() {
        let root = scratch("hostile");
        let places = places(&root);
        fs::write(places.home.join(".bashrc"), "mine\n").unwrap();
        fs::write(places.home.join("secret.txt"), "Exec=private\n").unwrap();
        let script = format!(
            r#"
R={INSIDE}/record; H="$HOME"
for f in net-install.json net-install-status connect-install.txt net-trial.json net-trial-status; do
  rm -f $R/$f; ln -s "$H/.bashrc" $R/$f
done
ls {INSIDE}/watched 2>/dev/null && echo SEEN
ln -s "$H/secret.txt" $R/download-1
mkfifo $R/download-2
mkdir -p "$H/.local/share/applications"
ln -s "{real}/secret.txt" "$H/.local/share/applications/leak.desktop"
rm -f $R/events; ln -s "$H/secret.txt" $R/events
echo done
"#,
            real = places.home.display()
        );
        let command = format!("bash -c {}", sandbox::shell_words(&[script]));
        let work = prepare(&places, &command, Distro::Ubuntu).unwrap();
        if !can_sandbox() {
            return;
        }
        let (ending, output) = run_here(&work, &places, Rc::default()).unwrap();
        assert_eq!(ending, Ending::Finished, "{output}");
        assert!(
            output.contains("done") && !output.contains("SEEN"),
            "{output}"
        );
        // The links do lead to the person's files, seen from outside.
        assert_eq!(
            fs::read_to_string(work.record().join("download-1")).unwrap(),
            "Exec=private\n"
        );
        let report = collect(&work, &places, ending, &output);
        assert_eq!(
            fs::read_to_string(places.home.join(".bashrc")).unwrap(),
            "mine\n"
        );
        assert!(!format!("{report:?}").contains("private"), "{report:?}");
        assert_eq!(
            read_made(&work, ".local/share/applications/leak.desktop"),
            ""
        );
        // The recording itself is whole (when pasta is here to make one).
        if system_program("pasta").is_some() {
            assert_eq!(report.network, gm_core::sandbox::Network::Recorded);
        }
        discard(&places, &work);
    }

    /// This computer's own services (Local AI's tools, a database, a dev
    /// server) listen on loopback because only this computer should reach
    /// them; an installer being tried isn't it.
    #[test]
    fn an_installer_cant_reach_this_computers_own_services() {
        let Some(router) = fs::read_to_string("/proc/net/route").ok().and_then(|t| {
            t.lines().find_map(|l| {
                let w: Vec<&str> = l.split_whitespace().collect();
                let gw = u32::from_str_radix(w.get(2)?, 16).ok()?;
                (w.get(1) == Some(&"00000000") && gw != 0)
                    .then(|| std::net::Ipv4Addr::from(gw.to_le_bytes()))
            })
        }) else {
            eprintln!("skipped: this computer has no network");
            return;
        };
        if system_program("pasta").is_none() || !can_sandbox() {
            eprintln!("skipped: pasta isn't here");
            return;
        }
        let service = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        service.set_nonblocking(true).unwrap();
        let port = service.local_addr().unwrap().port();
        let root = scratch("loopback");
        let places = places(&root);
        let script = format!(
            "for a in 127.0.0.1 {router}; do timeout 2 {INSIDE}/real-bash -c \"echo hi >/dev/tcp/$a/{port}\" 2>/dev/null; done; echo done"
        );
        let command = format!("bash -c {}", sandbox::shell_words(&[script]));
        let work = prepare(&places, &command, Distro::Ubuntu).unwrap();
        let (_, output) = run_here(&work, &places, Rc::default()).unwrap();
        assert!(output.contains("done"), "{output}");
        assert!(
            service.accept().is_err(),
            "the sandbox reached 127.0.0.1:{port} on this computer"
        );
        discard(&places, &work);
    }

    #[test]
    fn build_tools_come_after_the_computers_own_programs() {
        let path = sandbox_path(
            "/run/gimbal-sandbox/bin",
            "/home/k/.local/bin",
            "/home/k/.local/bin:/run/wrappers/bin:/run/current-system/sw/bin:/run/user/1000/x:/usr/bin",
            &[
                PathBuf::from("/nix/store/abc-gimbal-sandbox-tools/bin"),
                PathBuf::from("/nix/store/def-cmake/bin"),
            ],
        );
        assert_eq!(
            path,
            "/run/gimbal-sandbox/bin:/home/k/.local/bin:/run/current-system/sw/bin:/usr/bin:\
             /nix/store/abc-gimbal-sandbox-tools/bin:/nix/store/def-cmake/bin"
        );
    }

    #[test]
    fn a_failed_runs_own_logs_are_kept_with_the_home_as_a_tilde() {
        let root = scratch("keep-logs");
        let places = places(&root);
        let work = prepare(&places, "true", Distro::ThisSystem).unwrap();
        let logs = work.home().join(".demo/logs");
        fs::create_dir_all(&logs).unwrap();
        let home = s(&places.home);
        fs::write(
            logs.join("install.log"),
            format!("cd {home}/.demo\ngyp ERR! stack Error: not found: make\n"),
        )
        .unwrap();
        fs::write(logs.join("notes.txt"), "not a log").unwrap();
        // Written before the run: not this run's.
        let old = logs.join("old.log");
        fs::write(&old, "from before").unwrap();
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(work.started - 60))
            .unwrap();
        let dest = root.join("saved");
        let kept = keep_logs(&work, &places, &dest);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0].0, dest.join("demo-logs-install.log"));
        assert_eq!(
            kept[0].1,
            "cd ~/.demo\ngyp ERR! stack Error: not found: make\n"
        );
        let saved = fs::read_to_string(&kept[0].0).unwrap();
        assert!(
            saved.starts_with("From ~/.demo/logs/install.log\n\n"),
            "{saved}"
        );
        assert!(!saved.contains(&home));
        discard(&places, &work);
    }

    #[test]
    fn found_in_home_skips_recorded_and_hidden_entries() {
        let root = scratch("found");
        let places = places(&root);
        let apps = places.home.join(".local/share/applications");
        fs::create_dir_all(&apps).unwrap();
        fs::write(apps.join("zed.desktop"), "[Desktop Entry]\nName=Zed\n").unwrap();
        fs::write(apps.join("mine.desktop"), "[Desktop Entry]\nName=Mine\n").unwrap();
        fs::write(
            apps.join("hidden.desktop"),
            "[Desktop Entry]\nName=H\nNoDisplay=true\n",
        )
        .unwrap();
        let mut record = HomeApps::default();
        record.upsert(HomeApp {
            id: "mine".into(),
            name: "mine".into(),
            command: String::new(),
            installed: String::new(),
            files: vec![".local/share/applications/mine.desktop".into()],
            dirs: vec![],
            shell: vec![],
            locker: false,
        });
        assert_eq!(
            found_in_home(&places, &record),
            [("Zed".to_string(), "zed.desktop".to_string())]
        );
    }
}
