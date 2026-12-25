// SPDX-License-Identifier: GPL-3.0-or-later
//! gimbald: Gimbal OS's one privileged service (GIMBAL-OS-ARCHITECTURE.md
//! section 4; gimbal-manager-prompts/SCOPE-APPS.md, P1).
//!
//! It runs as root on the system bus as `io.github.kcanady21.Gimbal1`. Every
//! request is checked with polkit first; one job runs at a time; each job
//! changes the machine's data (`apps.json`), rebuilds, and puts the data
//! back if the rebuild fails. Gimbal Manager and, later, the `gimbal`
//! command are its clients; neither runs a rebuild itself.
//!
//! `gimbald --test-session` runs it on the session bus for the tests: no
//! polkit, refused as root, and every path and tool comes from
//! `GIMBALD_*` variables (see `Config::from_env`).
#![forbid(unsafe_code)]

mod ai_tools;
mod cleanup;
mod computer;
mod drives;
mod firewall;
mod gaming;
mod held;
mod history;
mod keyboard;
mod known_good;
mod many;
mod pinned;
mod polkit;
mod power;
mod restore;
mod rooms;
mod run;
mod service;
mod sharing;
mod staged;
mod update;
mod users;
mod watch;

use std::path::PathBuf;
use std::process::ExitCode;

/// Where things are and which programs to run.
#[derive(Debug, Clone)]
pub struct Config {
    /// The session bus, without polkit: tests only.
    pub test_session: bool,
    /// The machine config folder: `configuration.nix`, `flake.nix`, and the
    /// `apps.json` gimbald writes.
    pub config_dir: PathBuf,
    /// gimbald's own files: `incoming/` for a `.deb` being installed, `logs/`.
    pub state_dir: PathBuf,
    /// GC roots that keep each imported `.deb` in the Nix store.
    pub gcroots: PathBuf,
    /// The rebuild, as argv.
    pub rebuild: Vec<String>,
    pub nix_store: String,
    /// `nix`, for checking attributes the assistant picked (P6c3).
    pub nix: String,
    pub dpkg_deb: String,
    /// `unsquashfs`, for reading an AppImage's desktop file (P5a).
    pub unsquashfs: String,
    /// gimbal-nix's index of nixpkgs apps (`gm_core::nixindex`): the only
    /// attributes `InstallNixpkgs` accepts.
    pub nix_index: PathBuf,
    /// The NixOS package list (`gm_core::packages`): since P5b's F14, the
    /// other attributes `InstallNixpkgs` accepts.
    pub nix_packages: PathBuf,
    /// Seconds idle before gimbald exits, so the next call starts the
    /// newest one (P1b, R2); 0 never exits for being idle.
    /// `GIMBALD_IDLE_EXIT`, in both modes; the NixOS module sets it.
    pub idle_exit: u32,
    /// Tests only (`--test-session`): `authorized` waits this long, like a
    /// password prompt (`GIMBALD_TEST_AUTH_DELAY_MS`).
    pub test_auth_delay_ms: u64,
    /// Tests only: answer the first call with `Error.Restarting` and exit
    /// (`GIMBALD_TEST_CLOSING`).
    pub test_closing: bool,
    /// `git`, for asking which commit the followed branch has (P5e).
    pub git: String,
    /// `flatpak`, for masking system Flatpaks for SetPinned (M45 F2;
    /// `GIMBALD_FLATPAK` in tests).
    pub flatpak: String,
    /// The running kernel's release; `None` reads `/proc` (tests set it).
    pub kernel_release: Option<String>,
    /// The system profile whose generations are recorded and gone back to
    /// (H1); `None` turns records and going back off (tests that don't set
    /// `GIMBALD_PROFILE`).
    pub profile: Option<PathBuf>,
    /// The system the computer started (`/run/booted-system`), for the
    /// restart notice (H10).
    pub booted: Option<PathBuf>,
    /// `nix-env`, to point the profile at an earlier system (H3).
    pub nix_env: String,
    /// AI8's local-pages switch, root-owned (`/etc/gimbal/ai-tools.json`;
    /// `GIMBALD_AI_TOOLS` in tests).
    pub ai_tools_file: PathBuf,
    /// What runs `switch-to-configuration`: on the system, `systemd-run` as
    /// `nixos-rebuild` does, so the switch runs outside gimbald's unit;
    /// nothing in tests.
    pub switch_prefix: Vec<String>,
    /// Drives (M3): the tools, and where devices are found.
    pub mount: String,
    pub umount: String,
    pub findmnt: String,
    pub blkid: String,
    pub cryptsetup: String,
    /// `ntfs-3g.probe`: whether Windows left an NTFS drive hibernated.
    pub ntfs_probe: String,
    /// `/dev/disk/by-uuid`.
    pub by_uuid: PathBuf,
    /// `/dev/mapper`.
    pub mapper_dir: PathBuf,
    /// `systemctl`, to stop an encrypted drive's unlock step.
    pub systemctl: String,
    /// xkeyboard-config's `evdev.lst`, the layouts `SetKeyboard` accepts
    /// (M6 KB4; `GIMBALD_EVDEV_LST`, which the NixOS module sets).
    pub evdev_lst: PathBuf,
    /// The accounts (M11: the main one is uid 1000).
    pub passwd_file: PathBuf,
    /// `chpasswd`, `chage`, `loginctl`, and where homes are (M11).
    pub chpasswd: String,
    /// Samba's `smbpasswd`, for the sharing password (M21;
    /// `GIMBALD_SMBPASSWD`, which gimbal-nix sets when shared folders are
    /// on).
    pub smbpasswd: String,
    pub chage: String,
    pub loginctl: String,
    pub home_root: PathBuf,
    /// What's mounted where, as gimbald sees it (`GIMBALD_MOUNTINFO`).
    pub mountinfo: PathBuf,
    /// glibc's `share/i18n`, to check the locales `SetComputer` is given
    /// (M12; `GIMBALD_I18N`, which the NixOS module sets). Without it only
    /// their form is checked.
    pub i18n: Option<PathBuf>,
    /// gimbal-nix's `gimbal-snapshots`, for FreeSnapshots (M16 ST7;
    /// `GIMBALD_SNAPSHOTS_TOOL`, set when home snapshots are on). None:
    /// snapshots are off.
    pub snapshots_tool: Option<String>,
    /// The boot menu gimbald renames after writing a record (M27 BM6;
    /// `GIMBALD_LIMINE_CONF` in tests). None: left alone.
    pub limine_conf: Option<PathBuf>,
}

/// The idle time when `GIMBALD_IDLE_EXIT` isn't set: 10 minutes (Kyle).
pub const DEFAULT_IDLE_EXIT: u32 = 600;

fn idle_exit_from_env() -> u32 {
    std::env::var("GIMBALD_IDLE_EXIT")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(DEFAULT_IDLE_EXIT)
}

impl Config {
    fn system() -> Config {
        let config_dir = PathBuf::from("/etc/nixos");
        Config {
            test_session: false,
            rebuild: vec![
                "nixos-rebuild".into(),
                "switch".into(),
                "--flake".into(),
                format!("{}#gimbal", config_dir.display()),
            ],
            config_dir,
            state_dir: PathBuf::from("/var/lib/gimbal"),
            gcroots: PathBuf::from("/nix/var/nix/gcroots/gimbal"),
            nix_store: "nix-store".into(),
            nix: "nix".into(),
            dpkg_deb: "dpkg-deb".into(),
            unsquashfs: "unsquashfs".into(),
            nix_index: PathBuf::from(gm_core::nixindex::PATH),
            nix_packages: PathBuf::from(gm_core::packages::PATH),
            idle_exit: idle_exit_from_env(),
            test_auth_delay_ms: 0,
            test_closing: false,
            git: "git".into(),
            flatpak: "flatpak".into(),
            kernel_release: None,
            profile: Some(PathBuf::from(gm_core::generations::PROFILE)),
            booted: Some(PathBuf::from(gm_core::generations::BOOTED)),
            nix_env: "nix-env".into(),
            ai_tools_file: PathBuf::from("/etc/gimbal/ai-tools.json"),
            switch_prefix: [
                "systemd-run",
                "-E",
                "LOCALE_ARCHIVE",
                "-E",
                "NIXOS_INSTALL_BOOTLOADER",
                "-E",
                "NIXOS_NO_CHECK",
                "--collect",
                "--no-ask-password",
                "--pipe",
                "--quiet",
                "--service-type=exec",
                "--unit=gimbal-switch-to-configuration",
            ]
            .map(String::from)
            .to_vec(),
            mount: "mount".into(),
            umount: "umount".into(),
            findmnt: "findmnt".into(),
            blkid: "blkid".into(),
            cryptsetup: "cryptsetup".into(),
            ntfs_probe: "ntfs-3g.probe".into(),
            by_uuid: PathBuf::from("/dev/disk/by-uuid"),
            mapper_dir: PathBuf::from("/dev/mapper"),
            systemctl: "systemctl".into(),
            evdev_lst: env_or("GIMBALD_EVDEV_LST", gm_core::keyboard::EVDEV_PATHS[0]).into(),
            passwd_file: env_or("GIMBALD_PASSWD", "/etc/passwd").into(),
            chpasswd: env_or("GIMBALD_CHPASSWD", "chpasswd"),
            smbpasswd: env_or("GIMBALD_SMBPASSWD", "smbpasswd"),
            chage: env_or("GIMBALD_CHAGE", "chage"),
            loginctl: env_or("GIMBALD_LOGINCTL", "loginctl"),
            home_root: env_or("GIMBALD_HOME_ROOT", "/home").into(),
            mountinfo: env_or("GIMBALD_MOUNTINFO", "/proc/self/mountinfo").into(),
            i18n: std::env::var("GIMBALD_I18N").ok().map(PathBuf::from),
            snapshots_tool: std::env::var("GIMBALD_SNAPSHOTS_TOOL").ok(),
            limine_conf: Some(PathBuf::from(gm_core::bootmenu::CONF)),
        }
    }

    /// The test setup: every path and tool from the environment.
    fn from_env() -> Result<Config, String> {
        let var =
            |name: &str| std::env::var(name).map_err(|_| format!("--test-session needs {name}"));
        Ok(Config {
            test_session: true,
            config_dir: var("GIMBALD_CONFIG_DIR")?.into(),
            state_dir: var("GIMBALD_STATE_DIR")?.into(),
            gcroots: var("GIMBALD_GCROOTS")?.into(),
            rebuild: vec![var("GIMBALD_REBUILD")?],
            nix_store: var("GIMBALD_NIX_STORE")?,
            nix: std::env::var("GIMBALD_NIX").unwrap_or_else(|_| "nix".into()),
            dpkg_deb: std::env::var("GIMBALD_DPKG_DEB").unwrap_or_else(|_| "dpkg-deb".into()),
            unsquashfs: std::env::var("GIMBALD_UNSQUASHFS").unwrap_or_else(|_| "unsquashfs".into()),
            nix_index: std::env::var("GIMBALD_NIX_INDEX")
                .unwrap_or_else(|_| gm_core::nixindex::PATH.into())
                .into(),
            nix_packages: std::env::var("GIMBALD_NIX_PACKAGES")
                .unwrap_or_else(|_| gm_core::packages::PATH.into())
                .into(),
            idle_exit: idle_exit_from_env(),
            test_auth_delay_ms: std::env::var("GIMBALD_TEST_AUTH_DELAY_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            test_closing: std::env::var("GIMBALD_TEST_CLOSING").is_ok_and(|v| v == "1"),
            git: std::env::var("GIMBALD_GIT").unwrap_or_else(|_| "git".into()),
            flatpak: std::env::var("GIMBALD_FLATPAK").unwrap_or_else(|_| "flatpak".into()),
            kernel_release: std::env::var("GIMBALD_KERNEL_RELEASE").ok(),
            profile: std::env::var("GIMBALD_PROFILE").ok().map(PathBuf::from),
            booted: std::env::var("GIMBALD_BOOTED").ok().map(PathBuf::from),
            nix_env: std::env::var("GIMBALD_NIX_ENV").unwrap_or_else(|_| "nix-env".into()),
            ai_tools_file: std::env::var("GIMBALD_AI_TOOLS")
                .unwrap_or_else(|_| "/etc/gimbal/ai-tools.json".into())
                .into(),
            switch_prefix: Vec::new(),
            mount: env_or("GIMBALD_MOUNT", "mount"),
            umount: env_or("GIMBALD_UMOUNT", "umount"),
            findmnt: env_or("GIMBALD_FINDMNT", "findmnt"),
            blkid: env_or("GIMBALD_BLKID", "blkid"),
            cryptsetup: env_or("GIMBALD_CRYPTSETUP", "cryptsetup"),
            ntfs_probe: env_or("GIMBALD_NTFS_PROBE", "ntfs-3g.probe"),
            by_uuid: env_or("GIMBALD_BY_UUID", "/dev/disk/by-uuid").into(),
            mapper_dir: env_or("GIMBALD_MAPPER_DIR", "/dev/mapper").into(),
            systemctl: env_or("GIMBALD_SYSTEMCTL", "systemctl"),
            evdev_lst: env_or("GIMBALD_EVDEV_LST", gm_core::keyboard::EVDEV_PATHS[0]).into(),
            passwd_file: env_or("GIMBALD_PASSWD", "/etc/passwd").into(),
            chpasswd: env_or("GIMBALD_CHPASSWD", "chpasswd"),
            smbpasswd: env_or("GIMBALD_SMBPASSWD", "smbpasswd"),
            chage: env_or("GIMBALD_CHAGE", "chage"),
            loginctl: env_or("GIMBALD_LOGINCTL", "loginctl"),
            home_root: env_or("GIMBALD_HOME_ROOT", "/home").into(),
            mountinfo: env_or("GIMBALD_MOUNTINFO", "/proc/self/mountinfo").into(),
            i18n: std::env::var("GIMBALD_I18N").ok().map(PathBuf::from),
            snapshots_tool: std::env::var("GIMBALD_SNAPSHOTS_TOOL").ok(),
            limine_conf: std::env::var("GIMBALD_LIMINE_CONF").ok().map(PathBuf::from),
        })
    }
}

/// A `GIMBALD_*` setting, or its default (tests).
fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.into())
}

/// The effective uid, from /proc (gimbald forbids unsafe code, and std has
/// no getuid).
fn running_as_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(2).map(|u| u == "0"))
        })
        .unwrap_or(false)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = match args.as_slice() {
        [] => {
            if !running_as_root() {
                eprintln!("gimbald: runs as root (systemd starts it). Tests use --test-session.");
                return ExitCode::FAILURE;
            }
            Config::system()
        }
        [word] if word == "watch" => {
            if !running_as_root() {
                eprintln!("gimbald: watch runs as root (gimbal-watcher.service starts it).");
                return ExitCode::FAILURE;
            }
            return match watch::run(std::path::Path::new("/run/gimbal-watcher/socket")) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("gimbald watch: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        [flag] if flag == "--test-session" => {
            if running_as_root() {
                eprintln!("gimbald: --test-session skips polkit and is refused as root.");
                return ExitCode::FAILURE;
            }
            match Config::from_env() {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("gimbald: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        _ => {
            eprintln!("usage: gimbald [watch | --test-session]");
            return ExitCode::FAILURE;
        }
    };
    match service::run(config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gimbald: {e}");
            ExitCode::FAILURE
        }
    }
}
