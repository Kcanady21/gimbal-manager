# M26: Firewall

Built by Claude on Dec 8, 2026, after Kyle said "Build as written". That
means FW2 (Gimbal OS moves to firewalld), FW7 (Sharing's openings stay on
every network) and FW8 (the laptop's SSH is left as it is) all went in as
the brief wrote them. The brief is
`../gimbal-manager-prompts/M26-firewall.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m26-logs/`.

Version: Gimbal Manager 0.35.0, local and not released. gimbal-nix has a
local commit too. At release, relock only the gimbal-manager input. The
firewall itself moves to firewalld with the gimbal-nix update.

## What was built

- **gm-core `firewall.rs`:**
  - `FirewallFile` (`firewall.json`, version 1). Each opening has a name,
    an optional preset, TCP and UDP ranges `[from, to]`, and `where`
    (`home` or `everywhere`).
  - The checks: at most 50 openings and 16 ranges per opening; ports
    1–65535; at most 1,000 ports per range; names up to 64 characters with
    no control characters; only known presets.
  - The 6 presets: KDE Connect, LocalSend, Syncthing, Warpinator, Minecraft
    server, Spotify Connect.
  - Typed ports ("8080, 3000-3010") and `custom_opening` (the dialog's
    checks).
  - Ports in words ("TCP and UDP 1714–1764"), with neighbouring ports
    joined.
  - `system_rows`: `firewall-open.json` turned into rows in words. Module
    names become a title and where to change it (SSH, printers, shared
    folders, remote desktop, Steam, Tailscale). SSH that doesn't come from
    Sharing says "Turned on by this computer's own settings" (FW8).
  - `firewall.json` added to History's tracked files and to Export &
    restore's choice files ("Firewall openings").
- **gimbald:**
  - `SetFirewall(s json) -> u job`, polkit `io.github.kcanady21.gimbal.firewall`
    (auth_admin_keep);
  - check, write (0644), one rebuild, the old file put back on failure;
  - RestoreChoices also takes `firewall.json`.
- **gm-network `zones.rs`:**
  - `places()`: saved Wi-Fi and wired connections with their zone and
    whether they're connected;
  - `set_zone()`: `connection.zone` through `Update`. A connected network
    gets `Device.Reapply` instead of a reconnect.
- **gm-system:** `set_firewall`.
- **gm-ui `firewall_page.rs`:** Settings → Firewall, after Sharing
  (`--firewall`):
  - **This network**: "Treat as a home network";
  - **Open on this computer**, with "Open Sharing / Library / Network"
    buttons;
  - **Your openings**: each with a drop-down (Home networks only / Every
    network) and a Remove button;
  - **Open a port…**: Where, the ready-made openings not open yet, and
    "Your own" (name, TCP ports, UDP ports);
  - **Home networks**: a switch per saved network.
- **gimbal-nix `firewall.nix`:**
  - `services.firewalld.enable` + `networking.nftables.enable`;
  - "every network" openings go into `allowedTCP/UDPPortRanges` (firewalld's
    default zone, `nixos-fw-default`);
  - the **`gimbal-home`** zone: the default zone's ports, built from
    NixOS's own options, plus the "home only" openings;
  - `/etc/gimbal/firewall-open.json`: each module's openings, from the
    options' `definitionsWithLocations`, leaving out `firewall.nix`'s own;
  - `firewallFile` passed in `flake.nix` (null for the VM and the ISO).

## Different from the brief

- `SetFirewall` takes the JSON as a string, as `SetSharing` does, not as a
  file descriptor.
- **The home zone is built from `networking.firewall`'s options, not by
  reading the default zone back.** firewalld's `ports` option turns a range
  into the text "8080-8080" when read, and its own type then refuses that
  text. The first "every network" opening failed to build in the VM.
  gimbald put `firewall.json` back, as designed ("Couldn't change the
  firewall. Nothing was changed.").
- `--firewall` had to be added to the list of options main.rs hides from
  GApplication. Without it the VM said "Unknown option --firewall".
- The page joins neighbouring ports ("47998–48000"). Sunshine's ports
  otherwise read as a long list.

## Checks

`scripts/check.sh` passes (`m26-logs/check.log`): gimbald 54 (1 new),
gm-core 317 (10 new), gm-system 48, UI 162 (1 new:
`firewall_openings_and_home_networks`), cargo deny.

**Build VM** (a `#gimbal` stage with autologin plus a VM-only polkit rule
for `gimbal.firewall` and `gimbal.manage-apps`; gimbal-manager
`6xbxccn0…-0.35.0`):

1. **The switch to firewalld** (`deploy-vm.log`, `vm-1-boot.log`):
   - live: firewalld active, no failed units, SSH kept;
   - after a power-off and start: no failed units, and nftables holds only
     `inet firewalld` (the old iptables tables are gone);
   - `nixos-fw-default` holds 22/tcp and 5353/udp, and `enp0s1` is in it.
2. **Openings from the page** (`vm-2-openings.log`, `screens/`). Probes go
   from the host through QEMU `hostfwd_add` to a socat listener in the VM:
   - KDE Connect (home only) from the dialog;
   - "Web test" 8080/tcp (every network) from the dialog: Where, typed
     name and port;
   - with the network not home: 8080 answered, 1714 didn't;
   - "Treat as a home network" on (no password; NetworkManager said
     `gimbal-home`): both answered;
   - home switched off from the Home networks row: 8080 answered, 1714
     didn't;
   - Remove on Web test: 8080 no longer answered;
   - a saved Wi-Fi profile with a throwaway WPA password marked home: the
     zone was set, and **the saved password was kept**.
3. **Recipes under firewalld** (`vm-3-recipes.log`):
   - **Docker 29.9.3:** a container's published port answered from
     outside (Docker opens its published ports itself, as it does with
     iptables), and a container reached example.com. firewalld put
     `docker0` in its `docker` zone.
   - **Tailscale:** installed, `tailscaled` active, `tailscale0` up,
     logged out.
   - **Mullvad:** installed, daemon active, disconnected. Its status line
     with the network's public address was removed from the log.
   - **Steam** (evaluated, not installed): `steam.nix`'s ports appear in
     `firewall-open.json`.
   - **Sharing** (evaluated): sunshine, samba, samba-wsdd and sshd each
     map to their words.
4. **A failed rebuild** left `firewall.json` as before (the real failure
   in "Different").
5. **Afterwards** (`vm-4-cleanup.log`):
   - test profile, containers, Docker, Tailscale and Mullvad data removed;
   - the wired connection's zone cleared;
   - the VM back on the release (`d665b85`, system `jvccbcmn…`) and powered
     off.

**Not seen:**
- Tailscale or Mullvad traffic (no account was used);
- Proton VPN (a package only);
- a Wi-Fi network actually connected in the VM;
- KDE Connect with a real phone;
- the laptop.

The QEMU problems from M25 were avoided by powering off and starting
instead of rebooting. Two VM lessons for the probes:
- `hostfwd_add` with a stale net id does nothing quietly; leave the id out.
- The probe's `pkill -f` matched its own shell and killed the listener;
  it's now anchored on the store path.

## Released

Dec 8 as v0.35.0 (Kyle: "Release 0.35.0"):
- tag `v0.35.0` at `bb716d6`;
- gimbal-nix main=stable=`4bab494` (with `d984641`), relocked
  (`m26-logs/relock.log`);
- `deploy-release.log`: the release config switched the VM from iptables
  to firewalld live. The release build is the tested
  `6xbxccn0…-gimbal-manager-0.35.0`; firewalld is active; no failed units;
  the polkit action is installed;
- `publish-cache-4bab494.log`: gimbal-manager signed (`gimbal-cache-1`);
- the VM powered off.

Not on the laptop or the ISO yet (UPDATE-QUEUE.md). Restart once after the
laptop's update.
