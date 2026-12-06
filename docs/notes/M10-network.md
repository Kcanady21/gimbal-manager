# M10: Settings → Network

Built by Claude, Dec 6, 2026. Kyle: "Build as written". This is after his
two changes to the brief: the hotspot dropped, and a Tailscale section
added for Mullvad through Tailscale. The brief is
`../gimbal-manager-prompts/M10-network.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m10-logs/`.

Version: Gimbal Manager 0.19.0, released Dec 6 (Kyle: "Release 0.19.0"):
tag `v0.19.0` at `8340fb7`; gimbal-nix main=stable=`2f5c7a9` with
`network.nix` (`m10-logs/deploy-release.log`, `publish-cache-2f5c7a9.log`).

## What was built

### gm-core

- **`vpn.rs`:**
  - the kinds in words (WireGuard, OpenVPN, IPsec, "Cisco, Fortinet or
    GlobalProtect");
  - **WireGuard `.conf` files** read (keys, addresses, DNS, peers, allowed
    IPs, keepalive) into NetworkManager's `wireguard` settings. An interface
    name comes from the VPN's name. Problems are said in words; a key is
    never part of a message.
  - **The IPsec form:** IKEv1 or IKEv2, aggressive mode, group name, the
    gateway's identity, username, group key, "Save the password", and
    algorithms. It makes the NetworkManager-libreswan `vpn.data` and
    `secrets`, read back without secrets. Proposals use `-`, as libreswan 5
    wants.
  - **The OpenConnect form:** AnyConnect, Fortinet or GlobalProtect, and
    the gateway.
  - the overview types (wired ports, the Wi-Fi network in use, VPNs, their
    states in words).
- **`ipconfig.rs`:** a connection's details in words; IPv4 automatic or
  manual (address, router, DNS), checked, and turned into NetworkManager's
  properties (DNS in its network-order `au`).
- **`tailscale.rs`:** `tailscale status --json` read:
  - its state, this device, the tailnet;
  - the exit nodes: your devices, and Mullvad's by country and city, best
    first by Tailscale's Priority;
  - a search over countries, cities and codes;
  - the commands (`up`, `down`, `set --exit-node=…`,
    `--exit-node-allow-lan-access`);
  - LAN access from `tailscale debug prefs`;
  - errors in words.
- `settings::Value` gained `U32`, `U32List`, `StrMap` and `Dicts`, for
  VPN data, ports, DNS and address and peer lists.

### gm-network: `net.rs`

- The overview (wired ports, the Wi-Fi network in use, VPN connections with
  their state and "only its own networks").
- Details from NetworkManager's IP config objects.
- IPv4 settings read and changed; a connection that's on is brought up
  again to apply them.
- Adding, switching on and off, and deleting connections.
- **OpenVPN files** through NetworkManager's own import (`nmcli connection
  import type openvpn`, as the user).
- A watch on NetworkManager's signals while the page is shown.
- `examples/gm-net`: a terminal driver over the same code for the build VM,
  and the flake's `gm-net` package. Not shipped.

### gm-system: `tailscale.rs`

- Runs `tailscale` as the user (its operator through Gimbal's recipe): the
  status, the prefs, the commands.

### Gimbal Manager: `network_page.rs`

- **Settings → Network**, after Wi-Fi, and `--network`.
- **Connections:** each wired port ("Connected · …", "Cable unplugged") and
  the Wi-Fi network in use, each with a details button:
  - **Now:** address, router, DNS, hardware address, speed, interface;
  - **IP settings:** automatic or manual IPv4.
- **VPN:**
  - each VPN with a switch and its state;
  - **Add a VPN…**: a WireGuard or OpenVPN file, or IPsec or OpenConnect
    typed in;
  - **a VPN's dialog:** its details, "Use this VPN for all traffic", and
    Forget.
- **Tailscale** (when it's installed):
  - on or off, with this device's name and address;
  - **Sign in…** when signed out;
  - **Exit node:** "None", your devices, Mullvad by country and city, with
    a search;
  - "Use the local network while connected".
- **Live while shown:** NetworkManager's signals; Tailscale read every
  three seconds.

### gimbal-nix: `network.nix` (new, in desktopModules)

- NetworkManager's plugins: openvpn, libreswan, openconnect.
- `services.libreswan` on, with NixOS's `config setup` plus
  `ikev1-policy=accept` (NE2).

## Different from the brief, or found while building

- **Noctalia is NetworkManager's secret agent** (step 0).
  - Connecting a VPN whose password isn't saved, from anywhere (the page,
    `nmcli`), opened Noctalia's Network panel with "Sign in to …" and a
    password field. Noctalia also lists VPNs with switches.
  - **So Gimbal Manager doesn't register an agent of its own** (NE3 had one
    while the page is open), which would only add a second prompt.
  - With another shell, that shell's own agent asks; if none does, the
    connection fails with "no secrets".
- **The IPsec group key is always saved.**
  - Noctalia's prompt has one password field, also when both the group key
    and the password are unsaved (step 0), so it can't ask for both.
  - A group key is the gateway's shared key, the same for everyone who
    uses it.
  - The personal password is asked every time unless "Save the password"
    is on (NE3's default).
- **Aggressive mode needs a group name with NetworkManager-libreswan.** With
  `aggrmode=yes` alone it used main mode (step 0). The form asks for the
  group name when aggressive mode is on.
  - FIT: Kyle's strongSwan script sends the laptop's LAN address as its
    identity. Whether FIT's gateway takes a group name instead is for the
    laptop check.
- **libreswan needs its own service:** NetworkManager's plugin talks to a
  running pluto and writes secrets to `/etc/ipsec.d`, so `network.nix`
  turns `services.libreswan` on (pluto runs from boot).
- **WireGuard and OpenVPN come from their files only;** typing them in
  isn't offered (providers give a file).
- **No hotspot** (Kyle).
- **Found in the VM, fixed:**
  - `net::add` sent the settings as a variant (`(v)`), not `(a{sa{sv}})`;
  - Tailscale writes `null` for empty lists when signed out, which the
    reader refused, so the section didn't show. The tests' stand-in now
    has the real shape;
  - back to automatic sent an empty router, which NetworkManager refuses
    with no address; automatic now removes it.

## Checks

- **[observed] `scripts/check.sh` passes** (`m10-logs/check.log`).
  - **gm-core: 200**, 9 new: WireGuard files (good, two peers, ones that
    can't be used, keys never in messages); the IPsec form like FIT's
    (data, secrets, flags, read back, checks); OpenConnect and the kinds;
    addresses and DNS; manual and automatic; details in words; Tailscale
    signed in with Mullvad and signed out, and its commands.
  - **UI: 127**, 5 new:
    - connections and VPNs listed, switched;
    - details and a manual address;
    - a VPN's own settings and Forget;
    - adding by typing (IPsec, OpenConnect) and from files (WireGuard,
      bad files, OpenVPN and its failure), with no secret in the record;
    - Tailscale signed out, Sign in, signed in with Mullvad, LAN access,
      the exit-node list and search, a city, None, off and on, and a
      refusal in words.

    The AI-off walk passes with the page in it.
- **[observed] Step 0** (`step0-vm.log`, `step0-laptop.log`):
  - the laptop has no VPN plugins;
  - nixpkgs: vpnc removed, strongSwan's plugin IKEv2-only, libreswan 5.4.2
    drops IKEv1 by default;
  - **NetworkManager-libreswan against a FIT-like gateway** in a network
    namespace (IKEv1 aggressive, PSK + XAuth, AES-128/SHA-256/MODP2048,
    mode-config address and DNS; test secrets): ISAKMP SA established,
    XAuth passed, address 10.98.0.10, DNS 10.98.0.1, NetworkManager
    activated;
  - Noctalia answering the password (`screens/step0-noctalia-*.png`).
- **[observed] The build VM**, installed-style (this tree, VM-only
  autologin and Tailscale):
  1. **IPsec through the code the page uses** (`vm-1-ipsec.log`): added as
     kyle with the form's settings (stored as written; password asked
     every time; only its own networks). On the page
     (`screens/m10-1-page.png`) its **switch** brought up Noctalia's
     prompt; the typed password went through and the gateway logged XAuth
     success (`screens/m10-2…3`). The row showed "IPsec · Connected"; the
     switch off disconnected it.
  2. **The page** (`vm-2-page.log`):
     - Tailscale "Signed out" with Sign in (`screens/m10-4`); **Sign in…**
       started Tailscale's sign-in and opened login.tailscale.com in Zen
       (`screens/m10-5`), not signed in;
     - the VPN's dialog: its addresses, router, the gateway's DNS, "all
       traffic" off (`screens/m10-6`);
     - the wired Details: address, router, DNS, hardware address,
       interface (`screens/m10-7`).
  3. **WireGuard from a `.conf` file** (a peer in a namespace, test keys
     made in the VM; `vm-3-…log`): added, connected, handshake, ping
     through the tunnel. The open page showed it "Connected" by itself
     (`screens/m10-8`).
  4. **OpenVPN** `.ovpn` with its certificate beside it: imported by
     NetworkManager's own import and listed; a file that isn't one: "The
     file to import wasn't a valid OpenVPN client configuration."
  5. **A manual address** on the wired card (the VM's own values, so SSH
     stayed): stored and applied; back to automatic (after the fix): DHCP
     and its route again.
  - Afterwards the VM is back on gimbal-nix `3fa7f4f` (0.18.0): test
    connections, namespaces, the test gateway, Tailscale's state and the
    test USB mouse removed; powered off (`deploy-normal.log`).
- **Not checked:**
  - **Typing into the page's Add dialog and file chooser in the VM** (the
    VM's keyboard is Workman through QEMU; the file chooser is the
    portal's). The UI tests cover the dialog; the VM checks used the same
    code through `gm-net`.
  - **An OpenVPN or OpenConnect connection to a server** (no server in the
    VM). OpenConnect's sign-in is its plugin's own; whether Noctalia's
    agent can run it is for a real gateway.
  - **Tailscale signed in, Mullvad's exit nodes, LAN access:** no tailnet
    in the VM. The tests use the shape of Kyle's desktop's real output;
    the commands are Tailscale's own.
  - **A full-tunnel VPN** ("Use this VPN for all traffic" on): not turned
    on in the VM, where it would cut SSH.

## Real hardware (Kyle, on the laptop)

1. **FIT's VPN:** Add a VPN → IPsec, IKEv1, aggressive, gateway
   fitvpn.fit.edu, the gateway's identity 163.118.181.14, algorithms
   `aes128-sha2_256-modp2048,aes128-sha2_256-modp2048`, your username, the
   group key.
   - The group name: try what FIT gives. If it fails, note it: the script
     used the laptop's address as its identity.
   - Switch it on, type the password in Noctalia's prompt, approve the Duo
     push, then `ssh panther`.
2. **Tailscale with Mullvad:** Exit node → a country and city → check the
   address you appear from → None.
3. **A wired connection** (dock or adapter), if one's around: Details.
