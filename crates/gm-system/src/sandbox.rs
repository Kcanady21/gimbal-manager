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
const INSIDE: &str = "/run/gimbal-sandbox";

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
}

impl Work {
    pub fn home(&self) -> PathBuf {
        self.dir.join("home")
    }
    pub fn record(&self) -> PathBuf {
        self.dir.join("record")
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
case $name in
  sudo|doas|pkexec)
    rec root "$name" "$@"
    while [ $# -gt 0 ]; do
      case $1 in
        -u|-g|-p|-C|-h|-U|-D|-r|-t|--user|--group|--prompt) shift 2 ;;
        --) shift; break ;;
        -*) shift ;;
        *) break ;;
      esac
    done
    [ $# -eq 0 ] && exit 0
    inner=${{1##*/}}
    case $inner in bash|sh|curl|wget) exit 0 ;; esac
    if [ -x "{INSIDE}/bin/$inner" ]; then
      shift
      GIMBAL_SANDBOX_SUDO=1 exec "{INSIDE}/bin/$inner" "$@"
    fi
    exit 0 ;;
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
rec tool "${{GIMBAL_SANDBOX_SUDO:-0}}" "$name" "$@"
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
    };
    // ~/.local/bin exists and is on PATH, as on Gimbal OS
    // (localBinInPath) and Ubuntu: direnv's installer, for one, needs a
    // writable folder on PATH (install-script test set, P6c4). Left empty,
    // it isn't copied.
    for d in [
        work.home(),
        work.home().join(".local/bin"),
        work.record(),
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
        .filter_map(|t| system_program(t).map(|p| (*t, p)))
        .collect();
    let tool = work.bin().join("tool");
    write_exec(&tool, &tool_script(&real))?;
    let names = sandbox::FAKE_TOOLS
        .iter()
        .chain(distro.package_tools())
        .chain(real.iter().map(|(n, _)| n));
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
pub fn argv(work: &Work, places: &Places) -> Result<Vec<String>, String> {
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

    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let user = env("USER").unwrap_or_else(|| glib::user_name().to_string_lossy().into_owned());
    let host_path = env("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    let own_bin = format!("{INSIDE}/bin");
    let local_bin = s(&places.home.join(".local/bin"));
    let path: Vec<&str> = [own_bin.as_str(), local_bin.as_str()]
        .into_iter()
        .chain(host_path.split(':').filter(|d| {
            !d.is_empty()
                && !d.starts_with("/run/wrappers")
                && !d.starts_with("/run/user")
                && *d != local_bin
        }))
        .collect();
    let mut setenv = |k: &str, v: String| a.extend(["--setenv".into(), k.into(), v]);
    setenv("HOME", s(&places.home));
    setenv("USER", user.clone());
    setenv("LOGNAME", user);
    setenv("SHELL", env("SHELL").unwrap_or_else(|| "/bin/bash".into()));
    setenv("PATH", path.join(":"));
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
    a.extend([
        format!("{INSIDE}/bin/bash"),
        "-c".into(),
        work.command.clone(),
    ]);
    Ok(a)
}

/// Stops a run from the page (Stop, or the time limit).
#[derive(Default)]
pub struct Control {
    child: RefCell<Option<gio::Subprocess>>,
    stopped: Cell<bool>,
    timed_out: Cell<bool>,
}

impl Control {
    pub fn stop(&self) {
        self.stopped.set(true);
        if let Some(c) = self.child.borrow().as_ref() {
            c.force_exit();
        }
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
    let argv = argv(work, places)?;
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let child = gio::Subprocess::newv(
        &args,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    )
    .map_err(|e| err("couldn't start the sandbox", e))?;
    control.child.replace(Some(child.clone()));
    let done = Rc::new(Cell::new(false));
    {
        let control = control.clone();
        let done = done.clone();
        glib::timeout_add_local_once(TIME_LIMIT, move || {
            if !done.get() {
                control.timed_out.set(true);
                control.stop();
            }
        });
    }
    let mut output = String::new();
    if let Some(stdout) = child.stdout_pipe() {
        let lines = gio::DataInputStream::new(&stdout);
        while let Ok(Some(bytes)) = lines.read_line_future(glib::Priority::DEFAULT).await {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim_end();
            line(text);
            output.push_str(text);
            output.push('\n');
            if output.len() > 2_000_000 {
                let cut = output.len() - 1_500_000;
                let cut = (cut..output.len())
                    .find(|i| output.is_char_boundary(*i))
                    .unwrap_or(0);
                output.drain(..cut);
            }
        }
    }
    let _ = child.wait_future().await;
    done.set(true);
    control.child.replace(None);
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

fn read_capped(path: &Path, max: u64, from_end: bool) -> String {
    let Ok(mut f) = fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if from_end && len > max {
        use std::io::Seek;
        let _ = f.seek(std::io::SeekFrom::Start(len - max));
    }
    let mut bytes = Vec::new();
    let _ = f.take(max).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Every file, folder and link under `root`, relative to it.
fn walk(root: &Path) -> Vec<Entry> {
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
    for l in &mut report.looked_for {
        *l = l.replace(&format!("{home_str}/"), "~/");
    }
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
    let id = homeapps::slug(name);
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
    };
    record.upsert(app.clone());
    write_record(places, &record)?;
    Ok(app)
}

/// Deletes exactly the files an app was recorded with, its folders when
/// they're empty, and its lines in shell files.
pub fn remove(places: &Places, id: &str) -> Result<HomeApp, String> {
    let mut record = read_record(places)?;
    let app = record
        .remove(id)
        .ok_or_else(|| format!("“{id}” isn't in Gimbal's list."))?;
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

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let meta = fs::symlink_metadata(&src)?;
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
        let ctx = glib::MainContext::new();
        let (ending, output) = ctx
            .block_on(run(&work, &places, Rc::default(), |_| {}))
            .unwrap();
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
        });
        assert_eq!(
            found_in_home(&places, &record),
            [("Zed".to_string(), "zed.desktop".to_string())]
        );
    }
}
