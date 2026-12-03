# Gimbal Manager: rules for agents

Gimbal Manager is Gimbal OS's settings app and app manager in one: Rust, GTK4 +
libadwaita, for Wayland. The plan is `../gimbal-manager-prompts/SCOPE.md`; the
system design it fits into is `../gimbal-nix-prompts/GIMBAL-OS-ARCHITECTURE.md`.
Kyle owns it and approves every change.

## Layout

```
crates/gm-core      settings logic: Wi-Fi lists, eduroam form -> NM settings, failure messages. No GTK, no D-Bus.
crates/gm-network   NetworkManager over D-Bus (GIO), a fake for tests, examples/gm-wifi (a terminal driver)
crates/gm-ui        the app (binary gimbal-manager): window.rs (tabs, Settings sidebar), wifi_page.rs
packaging/          the .desktop file
scripts/            check.sh, headless.sh
tests/fixtures/     the Mango config for headless.sh
```

- `gm-core` and `gm-network` have `#![forbid(unsafe_code)]` and never depend
  on GTK (`deny.toml` enforces this).

## Paths and toolchain

```
PROJ="/home/kyle/Documents/03.) Code-Projects/gimbal-manager"
T="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin"
```

Quote every path. Run cargo with `PATH="$T:$PATH"`.

## Done means

`scripts/check.sh` passes: fmt, clippy `-D warnings`, the tests on a private
display (`scripts/headless.sh`), the release build and `cargo deny check`.
Never run the UI tests on the desktop's own display: their windows take the
keyboard focus.

## Rules

- **No root.** Settings that NetworkManager owns go over D-Bus as the user
  (the `networkmanager` group). Settings that change the Nix config will go
  through gimbald later (architecture section 4); never `sudo`, never edit
  `.nix` files.
- **Secrets** (Wi-Fi and eduroam passwords) travel only inside the D-Bus call
  and stay in NetworkManager. Never on a command line, in a file, a log or the
  environment (the `gm-wifi` example's `GM_WIFI_PASSWORD` is a test-only
  exception, used only in the build VM). Clear password fields after reading.
- **Tests use gm-network's fake** (`Source::Fake`). Never point a test at the
  real NetworkManager. Real-radio checks happen in the build VM with
  `mac80211_hwsim` + `hostapd` (docs/notes/M1.md).
- **Certificates go to NetworkManager as data, not paths**: NixOS runs
  wpa_supplicant sandboxed and unprivileged (docs/notes/M1.md).
- **Every user-facing string is plain words.**
- Only Claude and ChatGPT run git commands; changes to git state need Kyle's
  approval; push only when Kyle says "push". No sudo.
- Every source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`.
