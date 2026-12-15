// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8b's sandbox for added tools (decision 4): bubblewrap inside pasta's
//! network namespace, with a generated resolv.conf, unreachable routes for
//! this computer's services and the home network, the AI-D23 secrets list
//! covered, and only the grants the person gave. Pure argv builders; the
//! spawn side uses the same `SandboxCommand`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Added, Grants};
use crate::{secrets, tools};

/// Pasta's DNS forward address. Documentation range, so the unreachable
/// routes (10/8, 172.16/12, 192.168/16, 100.64/10, 169.254/16) don't cover
/// it, and pasta answers queries to it and forwards them to the host's
/// resolver — including Tailscale MagicDNS's 100.100.100.100.
pub const DNS_FORWARD: &str = "192.0.2.3";
pub const ROUTES_V4: [&str; 5] = [
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "100.64.0.0/10",
    "169.254.0.0/16",
];
pub const ROUTES_V6: [&str; 1] = ["fc00::/7"];
pub const ROUTE_TABLE: &str = "4242";
pub const DESKTOP_DIR: &str = "/run/gimbal/xdg";

pub const BLOCKED_ROW: &str = "Blocked from reaching this computer or your home network";
pub const BLOCKED_MODEL: &str = "This tool was blocked from reaching a program on this computer or the home network. The person can allow it in Settings → AI & Agents → Tools.";
pub const BLOCKED_MODEL_MAYBE: &str = "This tool may have been blocked from reaching a program on this computer or the home network. The person can allow it in Settings → AI & Agents → Tools.";

/// Where the runtime programs and host files are. Tests build one by hand;
/// `real_paths` finds the real ones.
#[derive(Debug, Clone)]
pub struct SandboxPaths {
    pub bwrap: PathBuf,
    pub pasta: PathBuf,
    pub ip: PathBuf,
    pub sh: PathBuf,
    pub generated_resolv: PathBuf,
    pub host_resolv: PathBuf,
    pub cert_file: PathBuf,
    pub hosts: PathBuf,
    pub passwd: PathBuf,
    pub group: PathBuf,
    pub nsswitch: PathBuf,
    pub system_link: PathBuf,
    pub ld_loader: Option<PathBuf>,
    pub bin_sh: Option<PathBuf>,
    pub env_bin: Option<PathBuf>,
    pub empty_file: PathBuf,
    pub path_dirs: Vec<String>,
    pub nix_ld: String,
    pub nix_ld_library_path: String,
    pub lang: String,
}

/// The path `flake.nix` and the unit build in at compile time, if any
/// (AI8b r1, F7.3). A director started outside its unit still finds these.
pub fn builtin_env(key: &str) -> Option<&'static str> {
    match key {
        "GIMBAL_BWRAP" => option_env!("GIMBAL_BWRAP"),
        "GIMBAL_PASTA" => option_env!("GIMBAL_PASTA"),
        "GIMBAL_IP" => option_env!("GIMBAL_IP"),
        "GIMBAL_SH" => option_env!("GIMBAL_SH"),
        "GIMBAL_NODE" => option_env!("GIMBAL_NODE"),
        "GIMBAL_NPM" => option_env!("GIMBAL_NPM"),
        "GIMBAL_UV" => option_env!("GIMBAL_UV"),
        "GIMBAL_PYTHON" => option_env!("GIMBAL_PYTHON"),
        _ => None,
    }
}

fn canonical_or(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|d| {
        let p = d.join(name);
        if p.is_file() {
            Some(canonical_or(&p))
        } else {
            None
        }
    })
}

/// A program by its environment variable, then the built-in path from the
/// build, then `PATH` (AI8b r1, F7.3), like `gimbal-apt-bridge.rs`'s bwrap.
pub fn program_path(key: &str, name: &str) -> PathBuf {
    if let Some(p) = std::env::var_os(key).filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    if let Some(p) = builtin_env(key).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(p);
        if p.exists() {
            return p;
        }
    }
    find_on_path(name).unwrap_or_else(|| PathBuf::from(name))
}

fn runtime_path_dirs() -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    let mut add = |p: Option<PathBuf>| {
        if let Some(p) = p {
            let dir = if p.is_dir() {
                p
            } else {
                p.parent().map(Path::to_path_buf).unwrap_or(p)
            };
            let s = dir.display().to_string();
            if !dirs.contains(&s) {
                dirs.push(s);
            }
        }
    };
    for key in ["GIMBAL_NODE", "GIMBAL_NPM", "GIMBAL_UV", "GIMBAL_PYTHON"] {
        let p = std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                builtin_env(key)
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .filter(|p| p.exists())
            });
        add(p);
    }
    for d in ["/run/current-system/sw/bin", "/usr/bin", "/bin"] {
        if !dirs.iter().any(|x| x == d) {
            dirs.push(d.to_string());
        }
    }
    dirs
}

/// Builds the real paths, makes the generated resolv.conf and the empty
/// cover file, and returns them.
pub fn real_paths(tool_dir: &Path, generated_resolv: &Path) -> Result<SandboxPaths, String> {
    if let Some(d) = tool_dir.join("home").parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("Couldn't make the tool's folder: {e}"))?;
    }
    std::fs::create_dir_all(tool_dir.join("home"))
        .map_err(|e| format!("Couldn't make the tool's folder: {e}"))?;
    let empty_file = tool_dir.join(".gimbal-empty");
    if !empty_file.exists() {
        std::fs::write(&empty_file, "")
            .map_err(|e| format!("Couldn't prepare the sandbox: {e}"))?;
    }
    if let Some(d) = generated_resolv.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(
        generated_resolv,
        format!("nameserver {DNS_FORWARD}\noptions edns0\n"),
    )
    .map_err(|e| format!("Couldn't write the sandbox's nameserver file: {e}"))?;
    let bwrap = program_path("GIMBAL_BWRAP", "bwrap");
    let pasta = program_path("GIMBAL_PASTA", "pasta");
    let ip = program_path("GIMBAL_IP", "ip");
    let sh = program_path("GIMBAL_SH", "sh");
    let sh = if sh.exists() {
        sh
    } else {
        PathBuf::from("/bin/sh")
    };
    let system_link = PathBuf::from("/run/current-system");
    let system_link = if system_link.exists() {
        canonical_or(&system_link)
    } else {
        system_link
    };
    let cert = if Path::new("/etc/ssl/certs/ca-certificates.crt").exists() {
        canonical_or(Path::new("/etc/ssl/certs/ca-certificates.crt"))
    } else {
        PathBuf::from("/etc/ssl/certs/ca-certificates.crt")
    };
    Ok(SandboxPaths {
        bwrap,
        pasta,
        ip,
        sh,
        generated_resolv: generated_resolv.to_path_buf(),
        host_resolv: canonical_or(Path::new("/etc/resolv.conf")),
        cert_file: cert,
        hosts: canonical_or(Path::new("/etc/hosts")),
        passwd: canonical_or(Path::new("/etc/passwd")),
        group: canonical_or(Path::new("/etc/group")),
        nsswitch: canonical_or(Path::new("/etc/nsswitch.conf")),
        system_link,
        ld_loader: std::fs::canonicalize("/lib64/ld-linux-x86-64.so.2").ok(),
        bin_sh: std::fs::canonicalize("/bin/sh").ok(),
        env_bin: std::fs::canonicalize("/usr/bin/env").ok(),
        empty_file,
        path_dirs: runtime_path_dirs(),
        nix_ld: std::env::var("NIX_LD")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/run/current-system/sw/share/nix-ld/lib/ld.so".into()),
        nix_ld_library_path: std::env::var("NIX_LD_LIBRARY_PATH")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/run/current-system/sw/share/nix-ld/lib".into()),
        lang: std::env::var("LANG")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "C.UTF-8".into()),
    })
}

/// What runs inside the sandbox: the command, its environment and grants.
#[derive(Debug, Clone, Default)]
pub struct SandboxSpec {
    pub tool_dir: PathBuf,
    pub real_home: PathBuf,
    pub grants: Grants,
    pub program: String,
    pub args: Vec<String>,
    /// The tool's own settings (plain and keyring values resolved), never
    /// placed in argv.
    pub env: BTreeMap<String, String>,
    pub desktop_socket: Option<PathBuf>,
    /// A pasted program outside the Nix store: bound read-only at its path.
    pub bind_program: Option<PathBuf>,
    /// `XDG_RUNTIME_DIR`: always covered by an empty tmpfs after the grants.
    pub runtime_dir: Option<PathBuf>,
}

/// One command line plus the environment it should inherit (the caller
/// clears its environment and sets exactly these).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxCommand {
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '/' | ':' | '=' | ',' | '+' | '@' | '%')
        })
    {
        return s.to_string();
    }
    let mut out = String::from("'");
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

fn join_cmd(args: &[String]) -> String {
    args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

/// The route commands run in pasta's namespace before bubblewrap starts.
/// `unreachable` routes in the main table plus a policy table so a host's
/// connected 192.168.x/24 (or ULA) doesn't beat the /16 or fc00::/7.
pub fn route_commands(ip: &Path) -> Vec<String> {
    let ip = s(ip);
    let mut cmds = Vec::new();
    for r in ROUTES_V4 {
        cmds.push(format!("{} route add unreachable {}", quote(&ip), r));
    }
    for r in ROUTES_V6 {
        cmds.push(format!("{} -6 route add unreachable {}", quote(&ip), r));
    }
    for r in ROUTES_V4 {
        cmds.push(format!(
            "{} route add table {} unreachable {}",
            quote(&ip),
            ROUTE_TABLE,
            r
        ));
    }
    for r in ROUTES_V6 {
        cmds.push(format!(
            "{} -6 route add table {} unreachable {}",
            quote(&ip),
            ROUTE_TABLE,
            r
        ));
    }
    for r in ROUTES_V4 {
        cmds.push(format!(
            "{} rule add priority {} to {} lookup {}",
            quote(&ip),
            ROUTE_TABLE,
            r,
            ROUTE_TABLE
        ));
    }
    for r in ROUTES_V6 {
        cmds.push(format!(
            "{} -6 rule add priority {} to {} lookup {}",
            quote(&ip),
            ROUTE_TABLE,
            r,
            ROUTE_TABLE
        ));
    }
    cmds
}

/// bubblewrap's argv (before the program). Grants come first, then the
/// secrets covers, then the tool's own folder so it stays visible to itself
/// and no other tool's folder does.
pub fn bwrap_argv(paths: &SandboxPaths, spec: &SandboxSpec) -> Vec<String> {
    let mut a: Vec<String> = vec![s(&paths.bwrap)];
    for arg in [
        "--die-with-parent",
        "--new-session",
        "--unshare-all",
        "--share-net",
        "--cap-drop",
        "ALL",
    ] {
        a.push(arg.to_string());
    }
    a.extend(["--ro-bind", "/nix", "/nix"].map(String::from));
    if paths.system_link.exists() {
        a.extend([
            "--ro-bind".into(),
            s(&paths.system_link),
            "/run/current-system".into(),
        ]);
    }
    a.extend(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"].map(String::from));
    fn bind_ro(a: &mut Vec<String>, src: &Path, dest: &str) {
        if src.exists() {
            a.extend(["--ro-bind".into(), s(src), dest.to_string()]);
        }
    }
    bind_ro(
        &mut a,
        &paths.cert_file,
        "/etc/ssl/certs/ca-certificates.crt",
    );
    bind_ro(&mut a, &paths.hosts, "/etc/hosts");
    bind_ro(&mut a, &paths.passwd, "/etc/passwd");
    bind_ro(&mut a, &paths.group, "/etc/group");
    bind_ro(&mut a, &paths.nsswitch, "/etc/nsswitch.conf");
    let resolv = if spec.grants.local_network {
        &paths.host_resolv
    } else {
        &paths.generated_resolv
    };
    a.extend(["--ro-bind".into(), s(resolv), "/etc/resolv.conf".into()]);
    if let Some(ld) = &paths.ld_loader {
        bind_ro(&mut a, ld, "/lib64/ld-linux-x86-64.so.2");
    }
    if let Some(sh) = &paths.bin_sh {
        bind_ro(&mut a, sh, "/bin/sh");
    }
    if let Some(env) = &paths.env_bin {
        bind_ro(&mut a, env, "/usr/bin/env");
    }
    // Grants: folders first, then the desktop.
    for f in &spec.grants.folders {
        let p = Path::new(&f.path);
        a.push(if f.write {
            "--bind".into()
        } else {
            "--ro-bind".into()
        });
        a.push(s(p));
        a.push(s(p));
    }
    // The runtime folder (keyring, D-Bus, the director's socket) is always
    // hidden, even if a grant reached around it (AI8b r1, F4).
    if let Some(rt) = &spec.runtime_dir
        && rt.exists()
    {
        a.extend(["--tmpfs".into(), s(rt)]);
    }
    // Secrets covers, after any granted home folder.
    for (p, file) in secrets::paths(&spec.real_home) {
        // If the path doesn't exist on the host, nothing is there to hide
        // and bwrap couldn't create a mountpoint over a read-only grant.
        if !p.exists() {
            continue;
        }
        if file {
            a.extend(["--ro-bind".into(), s(&paths.empty_file), s(&p)]);
        } else {
            a.extend(["--tmpfs".into(), s(&p)]);
        }
    }
    // A pasted program outside the Nix store is bound read-only at its path.
    if let Some(p) = &spec.bind_program
        && p.exists()
        && !p.starts_with("/nix/")
        && !p.starts_with("/run/current-system/")
    {
        a.extend(["--ro-bind".into(), s(p), s(p)]);
    }
    // The tool's own folder, bound after the covers. `pin.json` stays
    // read-only inside it so a tool can't rewrite its own pin (AI8b r1, F1).
    a.extend(["--bind".into(), s(&spec.tool_dir), s(&spec.tool_dir)]);
    let pin_file = spec.tool_dir.join("pin.json");
    if pin_file.exists() {
        a.extend(["--ro-bind".into(), s(&pin_file), s(&pin_file)]);
    }
    if spec.grants.desktop
        && let Some(sock) = &spec.desktop_socket
    {
        let target = format!("{DESKTOP_DIR}/wayland-0");
        a.extend([
            "--dir".into(),
            DESKTOP_DIR.into(),
            "--bind".into(),
            s(sock),
            target,
        ]);
    }
    a.extend(["--chdir".into(), s(&spec.tool_dir)]);
    a
}

/// The environment inside the sandbox: exactly PATH, HOME, LANG,
/// SSL_CERT_FILE, nix-ld's variables and the tool's own settings (plus the
/// desktop's two variables when the person granted windows). Never
/// XDG_RUNTIME_DIR without that grant.
pub fn sandbox_env(paths: &SandboxPaths, spec: &SandboxSpec) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("PATH".into(), paths.path_dirs.join(":"));
    env.insert("HOME".into(), s(&spec.tool_dir.join("home")));
    env.insert("LANG".into(), paths.lang.clone());
    env.insert(
        "SSL_CERT_FILE".into(),
        "/etc/ssl/certs/ca-certificates.crt".into(),
    );
    env.insert("NIX_LD".into(), paths.nix_ld.clone());
    env.insert(
        "NIX_LD_LIBRARY_PATH".into(),
        paths.nix_ld_library_path.clone(),
    );
    if spec.grants.desktop {
        env.insert("XDG_RUNTIME_DIR".into(), DESKTOP_DIR.into());
        env.insert("WAYLAND_DISPLAY".into(), "wayland-0".into());
    }
    for (k, v) in &spec.env {
        env.insert(k.clone(), v.clone());
    }
    env
}

/// The whole command: pasta + routes + bubblewrap when the network is
/// fenced, or bubblewrap alone with the host's plain shared network when
/// the person granted this computer and the home network.
pub fn sandbox_command(paths: &SandboxPaths, spec: &SandboxSpec) -> SandboxCommand {
    let inner_bwrap = {
        let mut b = bwrap_argv(paths, spec);
        b.push(spec.program.clone());
        b.extend(spec.args.clone());
        b
    };
    let env = sandbox_env(paths, spec);
    if spec.grants.local_network {
        return SandboxCommand {
            argv: inner_bwrap,
            env,
        };
    }
    let mut script = String::from("set -e; ");
    script.push_str(&route_commands(&paths.ip).join("; "));
    script.push_str("; exec ");
    script.push_str(&join_cmd(&inner_bwrap));
    let mut argv = vec![
        s(&paths.pasta),
        "-q".into(),
        "--config-net".into(),
        "--no-map-gw".into(),
        "-T".into(),
        "none".into(),
        "-U".into(),
        "none".into(),
        "-t".into(),
        "none".into(),
        "-u".into(),
        "none".into(),
        "--dns-forward".into(),
        DNS_FORWARD.into(),
        "--".into(),
        s(&paths.sh),
        "-c".into(),
        script,
    ];
    argv.shrink_to_fit();
    SandboxCommand { argv, env }
}

/// Docker's own command line (decision 7): Gimbal builds it, never the
/// entry's or pasted command's options. The image is always by digest; `-e
/// NAME` passes settings through the environment, never argv; only granted
/// folders are mounted.
pub fn docker_argv(
    docker: &Path,
    added: &Added,
    image: &str,
    real_home: &Path,
    tool_dir: &Path,
) -> Vec<String> {
    let mut a = vec![
        s(docker),
        "run".into(),
        "-i".into(),
        "--rm".into(),
        "--init".into(),
        "--pull".into(),
        "never".into(),
        "--cap-drop".into(),
        "ALL".into(),
        "--security-opt".into(),
        "no-new-privileges".into(),
    ];
    let mut names: Vec<String> = added.env.keys().cloned().collect();
    for k in &added.env_keys {
        if !names.contains(k) {
            names.push(k.clone());
        }
    }
    names.sort();
    for n in names {
        a.push("-e".into());
        a.push(n);
    }
    for f in &added.grants.folders {
        let mut v = format!("{}:{}", f.path, f.path);
        if !f.write {
            v.push_str(":ro");
        }
        a.extend(["-v".into(), v]);
    }
    // AI-D23's secrets stay hidden whatever the grant (AI8b r1, F3).
    let empty_file = tool_dir.join(".gimbal-empty");
    for (p, file) in secrets::paths(real_home) {
        if !p.exists() {
            continue;
        }
        let inside = added
            .grants
            .folders
            .iter()
            .any(|f| p.starts_with(Path::new(&f.path)));
        if !inside {
            continue;
        }
        if file {
            a.extend([
                "-v".into(),
                format!("{}:{}:ro", empty_file.display(), p.display()),
            ]);
        } else {
            a.extend([
                "--mount".into(),
                format!("type=tmpfs,destination={}", p.display()),
            ]);
        }
    }
    if added.grants.desktop {
        // A granted desktop is only the Wayland socket.
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") {
            let d = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
            let sock = PathBuf::from(rt).join(&d);
            a.extend([
                "-v".into(),
                format!("{}:{}/wayland-0", sock.display(), DESKTOP_DIR),
                "-e".into(),
                "XDG_RUNTIME_DIR".into(),
                "-e".into(),
                "WAYLAND_DISPLAY".into(),
            ]);
        }
    }
    a.push(image.to_string());
    a.extend(added.args.clone());
    a
}

/// Resolves a tool's environment settings, pulling keyring values by their
/// names and replacing `{name}` placeholders. A key never appears in argv.
pub fn resolve_env(
    added: &Added,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut env = added.env.clone();
    for name in &added.env_keys {
        let Some(key) = lookup(name) else {
            return Err(format!(
                "A key for {} is missing from the keyring: {name}.",
                added.title
            ));
        };
        let mut used = false;
        for v in env.values_mut() {
            let ph = format!("{{{name}}}");
            if v.contains(&ph) {
                *v = v.replace(&ph, &key);
                used = true;
            }
        }
        if !used || env.get(name).is_some_and(|v| v.is_empty()) {
            env.insert(name.clone(), key);
        }
    }
    Ok(env)
}

/// Whether an error text or stderr looks like a refused or unreachable
/// local connection (step 0's fixtures for Node, Python and Go).
pub fn looks_blocked(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    [
        "econnrefused",
        "connection refused",
        "network is unreachable",
        "no route to host",
        "ehostunreach",
        "all connection attempts failed",
        "connect call failed",
    ]
    .iter()
    .any(|m| t.contains(m))
}

fn local_for_error(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(a) => {
            let n = u32::from(a);
            let in_range = |base: [u8; 4], bits: u32| {
                let mask = if bits == 0 {
                    0
                } else {
                    u32::MAX << (32 - bits)
                };
                n & mask == u32::from(std::net::Ipv4Addr::from(base)) & mask
            };
            in_range([10, 0, 0, 0], 8)
                || in_range([100, 64, 0, 0], 10)
                || in_range([127, 0, 0, 0], 8)
                || in_range([169, 254, 0, 0], 16)
                || in_range([172, 16, 0, 0], 12)
                || in_range([192, 168, 0, 0], 16)
                || a.is_unspecified()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_private()
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return local_for_error(IpAddr::V4(v4));
            }
            let n = u128::from(a);
            let in_range = |base: &str, bits: u32| {
                let base: std::net::Ipv6Addr = base.parse().unwrap();
                let mask = if bits == 0 {
                    0
                } else {
                    u128::MAX << (128 - bits)
                };
                n & mask == u128::from(base) & mask
            };
            a.is_unspecified() || a.is_loopback() || in_range("fc00::", 7) || in_range("fe80::", 10)
        }
    }
}

fn host_from_after(text: &str, marker: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find(marker) {
        let mut i = from + pos + marker.len();
        let bytes = text.as_bytes();
        while i < bytes.len() && matches!(bytes[i], b'\'' | b'"' | b' ') {
            i += 1;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric()
                || matches!(bytes[i], b'.' | b'-' | b'_' | b'[' | b']' | b':'))
        {
            i += 1;
        }
        if i > start {
            out.push(text[start..i].to_string());
        }
        from = (from + pos + marker.len()).max(i);
        if from >= lower.len() {
            break;
        }
    }
    out
}

/// Whether the error text names an IP address or host that is local (so
/// the message can say "was blocked" rather than "may have been blocked").
pub fn names_address(text: &str) -> bool {
    let local_host = |h: &str| {
        let h = h.trim_end_matches('.').to_ascii_lowercase();
        h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local")
    };
    // Any IP address or localhost/`*.local` host in the text, with or
    // without a port or brackets.
    for raw in text
        .split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '(' | ')' | ',' | ';' | '/'))
    {
        if let Some(inside) = raw.strip_prefix('[')
            && let Some((inside, _rest)) = inside.split_once(']')
            && let Ok(ip) = inside.parse::<std::net::IpAddr>()
            && local_for_error(ip)
        {
            return true;
        }
        let token = raw.trim_matches(|c: char| {
            !c.is_ascii_alphanumeric() && !matches!(c, '.' | ':' | '[' | ']' | '-')
        });
        if let Ok(ip) = token.parse::<std::net::IpAddr>()
            && local_for_error(ip)
        {
            return true;
        }
        if let Some((host, port)) = token.rsplit_once(':')
            && !host.is_empty()
            && !port.is_empty()
            && port.chars().all(|c| c.is_ascii_digit())
        {
            if let Ok(ip) = host.parse::<std::net::IpAddr>() {
                if local_for_error(ip) {
                    return true;
                }
            } else if local_host(host) {
                return true;
            }
        }
        if local_host(token) {
            return true;
        }
    }
    // Dotless host names in places errors name a host: `host=...`,
    // "to host ...", `dial tcp ...`, or immediately after `://`.
    let mut markers = vec!["host=", "host =", "to host ", "dial tcp ", "://"];
    let lower = text.to_ascii_lowercase();
    if lower.contains("cannot connect to host ") {
        markers.push("cannot connect to host ");
    }
    for marker in markers {
        for host in host_from_after(text, marker) {
            let host = host.split(':').next().unwrap_or(&host);
            let h = host.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-');
            if h.is_empty() {
                continue;
            }
            if let Ok(ip) = h.parse::<std::net::IpAddr>() {
                if local_for_error(ip) {
                    return true;
                }
                continue;
            }
            if tools::is_local_address_with_context(h, true) {
                return true;
            }
        }
    }
    false
}

pub fn blocked_model_line(text: &str) -> String {
    if names_address(text) {
        BLOCKED_MODEL.to_string()
    } else {
        BLOCKED_MODEL_MAYBE.to_string()
    }
}

pub const PIN_CHANGED_ROW: &str =
    "This tool's files changed since it was added. It runs in the sandbox.";

fn pin_file_value(tool_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(tool_dir.join("pin.json")).ok()?;
    let pin: serde_json::Value = serde_json::from_str(&text).ok()?;
    pin.get("pin").and_then(|p| p.as_str()).map(str::to_string)
}

/// Whether the tool folder's `pin.json` still holds the pin recorded in
/// `tools.json` (AI8b r1, F1).
pub fn pin_matches(tool_dir: &Path, added: &Added) -> bool {
    !added.pin.is_empty() && pin_file_value(tool_dir).as_deref() == Some(added.pin.as_str())
}

/// Whether the tool's files were changed after it was added: its `pin.json`
/// no longer matches the director's own copy.
pub fn pin_changed(tool_dir: &Path, added: &Added) -> bool {
    !added.pin.is_empty() && !pin_matches(tool_dir, added)
}

/// Resolves whether an added command tool may run outside the sandbox:
/// its `pin.json` must match the director's copy in `tools.json`, and the
/// id and that pin must both be in the root-owned file. The tool can't
/// rewrite either copy (AI8b r1, F1).
pub fn unsandboxed(ai_tools: &Path, tool_dir: &Path, added: &Added) -> bool {
    if !pin_matches(tool_dir, added) {
        return false;
    }
    let Ok(root) = std::fs::read_to_string(ai_tools) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&root) else {
        return false;
    };
    v.get("unsandboxed")
        .and_then(|u| u.as_array())
        .is_some_and(|a| {
            a.iter().any(|e| {
                e.get("id").and_then(|x| x.as_str()) == Some(added.id.as_str())
                    && e.get("pin").and_then(|x| x.as_str()) == Some(added.pin.as_str())
            })
        })
}

/// A tool's plain environment plus keyring values for Docker's `-e NAME`.
pub fn docker_env(
    added: &Added,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut env = resolve_env(added, lookup)?;
    if added.grants.desktop {
        env.insert("XDG_RUNTIME_DIR".into(), DESKTOP_DIR.into());
        env.insert("WAYLAND_DISPLAY".into(), "wayland-0".into());
    }
    let _ = tools::clean_id("x");
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{GrantedFolder, Grants};

    fn paths() -> SandboxPaths {
        SandboxPaths {
            bwrap: "/usr/bin/bwrap".into(),
            pasta: "/usr/bin/pasta".into(),
            ip: "/usr/bin/ip".into(),
            sh: "/bin/sh".into(),
            generated_resolv: "/scratch/resolv.conf".into(),
            host_resolv: "/etc/resolv.conf".into(),
            cert_file: "/etc/ssl/certs/ca-certificates.crt".into(),
            hosts: "/etc/hosts".into(),
            passwd: "/etc/passwd".into(),
            group: "/etc/group".into(),
            nsswitch: "/etc/nsswitch.conf".into(),
            system_link: "/run/current-system".into(),
            ld_loader: Some("/nix/store/ld-linux.so.2".into()),
            bin_sh: Some("/nix/store/bash/bin/sh".into()),
            env_bin: Some("/nix/store/coreutils/bin/env".into()),
            empty_file: "/tools/t/.gimbal-empty".into(),
            path_dirs: vec!["/run/current-system/sw/bin".into()],
            nix_ld: "/run/current-system/sw/share/nix-ld/lib/ld.so".into(),
            nix_ld_library_path: "/run/current-system/sw/share/nix-ld/lib".into(),
            lang: "C.UTF-8".into(),
        }
    }

    fn spec(grants: Grants) -> SandboxSpec {
        SandboxSpec {
            tool_dir: "/home/person/.local/share/gimbal-ai/tools/t".into(),
            real_home: "/home/person".into(),
            grants,
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "echo hi".into()],
            env: [("MY_TOKEN".into(), "sekret".into())].into_iter().collect(),
            desktop_socket: Some("/run/user/1000/wayland-0".into()),
            bind_program: None,
            runtime_dir: None,
        }
    }

    #[test]
    fn the_network_is_pasta_with_routes_and_a_generated_resolv() {
        let p = paths();
        let c = sandbox_command(&p, &spec(Grants::default()));
        assert_eq!(c.argv[0], "/usr/bin/pasta");
        for want in [
            "--config-net",
            "--no-map-gw",
            "-T",
            "none",
            "-U",
            "none",
            "-t",
            "none",
            "-u",
            "none",
            "--dns-forward",
            DNS_FORWARD,
        ] {
            assert!(c.argv.iter().any(|a| a == want), "missing {want}");
        }
        // All four forwards are off: loopback/gateway mapping and host ports.
        for flag in ["-T", "-U", "-t", "-u"] {
            let i = c
                .argv
                .iter()
                .position(|a| a == flag)
                .unwrap_or_else(|| panic!("no {flag}"));
            assert_eq!(
                c.argv.get(i + 1).map(String::as_str),
                Some("none"),
                "{flag}"
            );
        }
        let script = c.argv.last().unwrap();
        for r in ROUTES_V4.iter().chain(ROUTES_V6.iter()) {
            assert!(script.contains(r), "missing route {r}");
        }
        assert!(script.contains("unreachable"));
        assert!(script.contains("rule add"));
        assert!(script.contains("/scratch/resolv.conf"));
        assert!(!script.contains("'/etc/resolv.conf' '/etc/resolv.conf'"));
        assert!(!script.contains("sekret"), "a key reached argv");
        assert_eq!(
            c.env["HOME"],
            "/home/person/.local/share/gimbal-ai/tools/t/home"
        );
        assert!(!c.env.contains_key("XDG_RUNTIME_DIR"));
        assert_eq!(c.env["MY_TOKEN"], "sekret");
        assert!(c.env.contains_key("SSL_CERT_FILE"));
        assert!(c.env.contains_key("NIX_LD"));
        assert!(c.env.contains_key("NIX_LD_LIBRARY_PATH"));
        // The whole host environment wasn't inherited.
        assert!(!c.env.contains_key("PATH_TO_SECRETS"));
    }

    #[test]
    fn secrets_are_covered_after_the_grant_and_before_the_tools_own_folder() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8b-covers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let tool = home.join(".local/share/gimbal-ai/tools/t");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::create_dir_all(&tool).unwrap();
        std::fs::write(home.join(".claude.json"), "").unwrap();
        let p = paths();
        let grants = Grants {
            folders: vec![GrantedFolder {
                path: home.display().to_string(),
                write: false,
            }],
            ..Default::default()
        };
        let mut sp = spec(grants);
        sp.tool_dir = tool.clone();
        sp.real_home = home.clone();
        let c = sandbox_command(&p, &sp);
        let argv = c.argv.last().unwrap();
        let h = home.display().to_string();
        let t = tool.display().to_string();
        let grant_at = argv.find(&format!("--ro-bind {h} {h}")).unwrap();
        let ssh_at = argv.find(&format!("--tmpfs {h}/.ssh")).unwrap();
        let ai_at = argv
            .find(&format!("--tmpfs {h}/.local/share/gimbal-ai"))
            .unwrap();
        let own_at = argv.find(&format!("--bind {t} {t}")).unwrap();
        std::fs::write(tool.join("pin.json"), r#"{"pin":"v1:abc"}"#).unwrap();
        let c2 = sandbox_command(&p, &sp);
        let argv2 = c2.argv.last().unwrap();
        let own2 = argv2.find(&format!("--bind {t} {t}")).unwrap();
        let pin2 = argv2
            .find(&format!("--ro-bind {t}/pin.json {t}/pin.json"))
            .unwrap();
        assert!(own2 < pin2, "pin.json is read-only after the tool folder");
        assert!(grant_at < ssh_at && ssh_at < ai_at && ai_at < own_at);
        assert!(argv.contains(&format!(
            "--ro-bind /tools/t/.gimbal-empty {h}/.claude.json"
        )));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_runtime_folder_is_covered_after_a_grant() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8b-runtime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let runtime = root.join("run/user/1000");
        let tool = home.join(".local/share/gimbal-ai/tools/t");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::create_dir_all(&tool).unwrap();
        let p = paths();
        let grants = Grants {
            folders: vec![GrantedFolder {
                path: home.display().to_string(),
                write: false,
            }],
            ..Default::default()
        };
        let mut sp = spec(grants);
        sp.tool_dir = tool.clone();
        sp.real_home = home.clone();
        sp.runtime_dir = Some(runtime.clone());
        let c = sandbox_command(&p, &sp);
        let argv = c.argv.last().unwrap();
        let grant_at = argv
            .find(&format!("--ro-bind {0} {0}", home.display()))
            .unwrap();
        let rt_at = argv
            .find(&format!("--tmpfs {}", runtime.display()))
            .unwrap();
        let own_at = argv
            .find(&format!("--bind {0} {0}", tool.display()))
            .unwrap();
        assert!(grant_at < rt_at && rt_at < own_at);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grants_add_folders_desktop_and_plain_network() {
        let p = paths();
        let grants = Grants {
            folders: vec![GrantedFolder {
                path: "/home/person/Notes".into(),
                write: true,
            }],
            desktop: true,
            local_network: true,
        };
        let c = sandbox_command(&p, &spec(grants));
        assert_eq!(c.argv[0], "/usr/bin/bwrap");
        assert!(!c.argv.iter().any(|a| a == "pasta"));
        assert!(
            c.argv
                .windows(2)
                .any(|w| w == ["--bind", "/home/person/Notes"])
        );
        assert!(c.argv.iter().any(|a| a == "/run/user/1000/wayland-0"));
        assert_eq!(c.env["XDG_RUNTIME_DIR"], DESKTOP_DIR);
        assert_eq!(c.env["WAYLAND_DISPLAY"], "wayland-0");
        let argv = c.argv.join(" ");
        assert!(argv.contains("/etc/resolv.conf"));
        assert!(!argv.contains("/scratch/resolv.conf"));
    }

    #[test]
    fn bwrap_argv_binds_a_grant_on_a_drive_under_run_media() {
        let p = paths();
        let notes = "/run/media/kyle/Nvme-Storage-1/Notes";
        let grants = Grants {
            folders: vec![GrantedFolder {
                path: notes.into(),
                write: false,
            }],
            ..Default::default()
        };
        let argv = bwrap_argv(&p, &spec(grants));
        assert!(
            argv.windows(3).any(|w| w == ["--ro-bind", notes, notes]),
            "{argv:?}"
        );
        let drive = "/run/media/kyle/Nvme-Storage-1";
        let grants = Grants {
            folders: vec![GrantedFolder {
                path: drive.into(),
                write: true,
            }],
            ..Default::default()
        };
        let argv = bwrap_argv(&p, &spec(grants));
        assert!(
            argv.windows(3).any(|w| w == ["--bind", drive, drive]),
            "{argv:?}"
        );
    }

    #[test]
    fn docker_argv_is_gimbals_own_with_digest_and_env_names_only() {
        let added = Added {
            id: "t".into(),
            title: "T".into(),
            kind: "oci".into(),
            package: "ghcr.io/x/t:1".into(),
            args: vec!["--flag".into()],
            env: [("PLAIN".into(), "v".into())].into_iter().collect(),
            env_keys: vec!["SECRET".into()],
            grants: Grants {
                folders: vec![GrantedFolder {
                    path: "/home/person/Notes".into(),
                    write: false,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let dir = std::env::temp_dir().join(format!("gimbal-ai8b-docker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("home");
        let tool = dir.join("tool");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".claude.json"), "").unwrap();
        std::fs::create_dir_all(&tool).unwrap();
        let a = docker_argv(
            Path::new("/usr/bin/docker"),
            &added,
            "ghcr.io/x/t@sha256:abc",
            &home,
            &tool,
        );
        assert_eq!(
            &a[..11],
            [
                "/usr/bin/docker",
                "run",
                "-i",
                "--rm",
                "--init",
                "--pull",
                "never",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges"
            ]
        );
        assert!(a.windows(2).any(|w| w == ["-e", "PLAIN"]));
        assert!(a.windows(2).any(|w| w == ["-e", "SECRET"]));
        assert!(!a.iter().any(|x| x == "v" || x == "sekret"));
        assert!(
            a.windows(2)
                .any(|w| w == ["-v", "/home/person/Notes:/home/person/Notes:ro"])
        );
        assert!(a.last().unwrap() == "--flag");
        assert!(a.iter().any(|x| x == "ghcr.io/x/t@sha256:abc"));
        // No covers were added for a folder grant that doesn't contain them.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn docker_covers_secrets_inside_a_granted_home() {
        let dir =
            std::env::temp_dir().join(format!("gimbal-ai8b-docket-cov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("home");
        let tool = dir.join("tool");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_test"), "x").unwrap();
        std::fs::write(home.join(".claude.json"), "x").unwrap();
        std::fs::create_dir_all(home.join(".local/share/keyrings")).unwrap();
        std::fs::create_dir_all(&tool).unwrap();
        let empty = tool.join(".gimbal-empty");
        std::fs::write(&empty, "").unwrap();
        let added = Added {
            id: "t".into(),
            title: "T".into(),
            kind: "oci".into(),
            package: "ghcr.io/x/t:1".into(),
            grants: Grants {
                folders: vec![GrantedFolder {
                    path: home.display().to_string(),
                    write: true,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let a = docker_argv(
            Path::new("/usr/bin/docker"),
            &added,
            "ghcr.io/x/t@sha256:abc",
            &home,
            &tool,
        );
        let grant_at = a
            .iter()
            .position(|x| x == &format!("{}:{}", home.display(), home.display()))
            .unwrap();
        let ssh_at = a
            .windows(2)
            .position(|w| {
                w[0] == "--mount"
                    && w[1] == format!("type=tmpfs,destination={}", home.join(".ssh").display())
            })
            .unwrap();
        assert!(grant_at < ssh_at, "covers come after the grant");
        assert!(a.windows(2).any(|w| w[0] == "--mount"
            && w[1]
                == format!(
                    "type=tmpfs,destination={}",
                    home.join(".local/share/keyrings").display()
                )));
        assert!(a.windows(2).any(|w| w[0] == "-v"
            && w[1]
                == format!(
                    "{}:{}:ro",
                    empty.display(),
                    home.join(".claude.json").display()
                )));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocked_fixtures_are_all_spotted() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/blocked");
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let text = std::fs::read_to_string(&p).unwrap();
            assert!(looks_blocked(&text), "{}", p.display());
        }
    }

    #[test]
    fn blocked_errors_are_spotted_and_named() {
        for e in [
            "connect ECONNREFUSED 127.0.0.1:13591",
            "Connection refused",
            "Network is unreachable",
            "No route to host",
            "All connection attempts failed",
        ] {
            assert!(looks_blocked(e), "{e}");
        }
        assert!(!looks_blocked("401 Unauthorized: bad key"));
        assert!(!looks_blocked("500 Internal Server Error"));
        assert!(!looks_blocked(
            "Failed to connect to api.openai.com port 443: Connection timed out"
        ));
        assert!(!looks_blocked(
            "Failed to connect to api.example.com port 443"
        ));
        assert!(names_address("connect ECONNREFUSED 127.0.0.1:13591"));
        assert!(!names_address("All connection attempts failed"));
        assert!(blocked_model_line("All connection attempts failed").contains("may have been"));
        assert!(!names_address("ECONNREFUSED 203.0.113.9:443"));
        assert!(blocked_model_line("ECONNREFUSED 203.0.113.9:443").contains("may have been"));
        assert!(blocked_model_line("Connection refused 192.168.1.1:80").contains("was blocked"));
        assert!(names_address("Connection refused localhost:8123"));
        assert!(names_address("Connection refused notes.local:80"));
        assert!(names_address("Connection refused [::1]:8123"));
        assert!(names_address("Connection refused 127.0.0.1"));
        assert!(!names_address("Connection refused api.example.com:443"));
    }

    #[test]
    fn unsandboxed_needs_id_and_the_current_pin() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8b-unsb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tool = root.join("tools/t");
        std::fs::create_dir_all(&tool).unwrap();
        std::fs::write(tool.join("pin.json"), r#"{"pin":"v1:abc"}"#).unwrap();
        let added = Added {
            id: "t".into(),
            pin: "v1:abc".into(),
            ..Default::default()
        };
        let root_file = root.join("ai-tools.json");
        std::fs::write(&root_file, r#"{"unsandboxed":[{"id":"t","pin":"v1:abc"}]}"#).unwrap();
        assert!(unsandboxed(&root_file, &tool, &added));
        std::fs::write(tool.join("pin.json"), r#"{"pin":"v2:def"}"#).unwrap();
        assert!(
            !unsandboxed(&root_file, &tool, &added),
            "a changed pin drops it"
        );
        std::fs::write(
            &root_file,
            r#"{"unsandboxed":[{"id":"other","pin":"v2:def"}]}"#,
        )
        .unwrap();
        assert!(!unsandboxed(&root_file, &tool, &added));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rewritten_pin_json_does_not_escape_the_sandbox() {
        // F1: root file holds {x, old}, tools.json holds new, pin.json was
        // rewritten back to old by the tool.
        let root = std::env::temp_dir().join(format!("gimbal-ai8b-rewrite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tool = root.join("tools/x");
        std::fs::create_dir_all(&tool).unwrap();
        std::fs::write(tool.join("pin.json"), r#"{"pin":"old"}"#).unwrap();
        let added = Added {
            id: "x".into(),
            pin: "new".into(),
            ..Default::default()
        };
        let root_file = root.join("ai-tools.json");
        std::fs::write(&root_file, r#"{"unsandboxed":[{"id":"x","pin":"old"}]}"#).unwrap();
        assert!(!unsandboxed(&root_file, &tool, &added));
        assert!(pin_changed(&tool, &added));
        // Even if the root file matched the copy in tools.json, the changed
        // pin.json keeps it sandboxed.
        std::fs::write(&root_file, r#"{"unsandboxed":[{"id":"x","pin":"new"}]}"#).unwrap();
        assert!(!unsandboxed(&root_file, &tool, &added));
        std::fs::write(tool.join("pin.json"), r#"{"pin":"new"}"#).unwrap();
        assert!(unsandboxed(&root_file, &tool, &added));
        let _ = std::fs::remove_dir_all(&root);
    }
}
