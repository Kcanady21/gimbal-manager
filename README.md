# Gimbal Manager

The settings app and app manager of Gimbal OS, in one window with tabs.

The first release has **Settings → Wi-Fi**:

- the Wi-Fi switch and the networks in range, strongest first;
- joining open, WPA/WPA2 and WPA3 networks;
- a simple form for **eduroam** and other school or work logins: your email and
  password, with the usual settings filled in and an Advanced section for
  schools that differ;
- hidden networks by name;
- saved networks: connect automatically on or off, and forget.

It talks to NetworkManager directly and needs no administrator password for
Wi-Fi.

Rust, GTK4 and libadwaita. GPL-3.0-or-later.

```
nix build github:Kcanady21/gimbal-manager
```
