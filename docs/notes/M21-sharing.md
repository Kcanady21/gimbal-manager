# M21: Settings → Sharing & remote access

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (SR5, SR6 and SR7 as
written: shares need the sharing password; Sunshine; one release built in
two parts). The brief is `../gimbal-manager-prompts/M21-sharing.md`. Logs
and screenshots are in `../gimbal-nix-prompts/m21-logs/`.

Version: Gimbal Manager 0.30.0, released Dec 7 (Kyle: "Release 0.30.0"): tag
`v0.30.0` at `73d23bd`; gimbal-nix main=stable=`d493580`, with `f63fe0a`
(`sharing.nix` and the flake's `sharingFile`), and `m21-logs/relock.log`,
`deploy-release.log` and `publish-cache-d493580.log`.

## What was built

- **gm-core `sharing.rs`:**
  - `sharing.json` both ways (unknown keys refused);
  - `authorized_keys` lines checked: options, a known type, base64 that
    starts with the type's own name, the comment;
  - added once, removed, other lines kept;
  - `net usershare info` parsed;
  - share names from folder names;
  - Sunshine's answers (waiting devices, paired devices, yes/no) and PINs;
  - addresses from `ip`, curl config quoting;
  - Sunshine's stored-password format;
  - firewall and every other line of words.
- **gimbald `sharing.rs`:**
  - **`SetSharing`** checks the JSON, writes `sharing.json`, rebuilds, and
    puts the old file back on failure;
  - **`SetSharingPassword`** takes the password on a file descriptor and
    runs `smbpasswd -s -a` for the caller only (from the bus). It needs
    shared folders on, and there's no rebuild and no record;
  - polkit `gimbal.sharing`;
  - `sharing.json` joins the files History keeps.
- **gm-system `sharing.rs`:**
  - what's running;
  - addresses;
  - `authorized_keys` written private (0600 in a 0700 folder);
  - `net usershare`;
  - Sunshine:
    - starting and stopping it;
    - its credentials: generated once and kept in the keyring, or a private
      file when the keyring can't keep them. They're written into Sunshine's
      state as its own salted hash, so never on a command line;
    - its API through curl, with the password in a config on curl's
      standard input.
- **Settings → Sharing** (`sharing_page.rs`), after Network, and
  `--sharing`:
  - **This computer:** the name and `name.local`, **Change name…** (opens
    Time & language), the addresses, and what the firewall opens.
  - **Remote login:**
    - the switch;
    - "Connect with: ssh kyle@….local";
    - **Your keys:** each key, **Add a key…** (paste, checked), and
      Remove. When keys come from the computer's own configuration it says
      how many.
  - **Shared folders:**
    - the switch;
    - **Sharing password** (Set…, twice);
    - each shared folder with its address, **Read only / Can change**, and
      Stop sharing;
    - **Share a folder…**.
  - **Remote desktop:**
    - the switch;
    - **Pair a device…** (the waiting device every 2 s, its PIN, a name);
    - paired devices with Forget;
    - **Sunshine's own settings** (Open…).
- **gimbal-nix `f63fe0a`:**
  - **`sharing.nix`:**
    - each value with `mkOverride 90`;
    - SSH always keys only;
    - Samba usershares, wsdd, and gimbald's `GIMBALD_SMBPASSWD`;
    - Sunshine with `capture = wlr` and `origin_web_ui_allowed = pc`;
  - `mkInstalledSystem` passes `sharingFile`.

## Different from the brief, or found while building

- **The usershare folder is 1770 root:users, not a `sambashare` group.** A
  group added by the switch only reaches the next login: the page's own
  process didn't have it, so Share a folder… failed right after turning
  sharing on.
  - 1777 doesn't work either: Samba refuses a folder "writable by anyone".
  - `users` is every person's own group on NixOS, so it works at once.
    `usershare owner only` still lets each person share only their own
    folders.
- **A switch doesn't start or stop Sunshine.** Sunshine is a user service.
  After the job the page starts it as the person (or stops it), then makes
  its credentials.
- **Sunshine's stored password** is SHA-256 of the password and salt, with
  the digest's bytes **reversed**, in upper case. Plain SHA-256 was refused
  (401). The format was found by comparing with `sunshine --creds` on a
  throwaway value.
  - The page also stores the credentials again, once, whenever Sunshine
    answers 401, for example after its state was reset.
- **When the keyring can't keep Sunshine's password** (locked after an
  automatic login, or its prompt cancelled), it goes to
  `~/.local/state/gimbal-manager/sunshine-password` (0600 in a 0700
  folder). That's as private as Sunshine's own state file. With a normal
  login the keyring keeps it.
- **Keys from the computer's configuration** (`users.users.….openssh`, in
  `/etc/ssh/authorized_keys.d`) aren't listed or changed; the group's note
  counts them. Seen in the VM, whose own key comes from its
  `configuration.nix`.
- **The sharing password isn't shown as set or not:** only root can read
  Samba's list.
- **Pairing a real Moonlight wasn't possible** in the VM (its network is
  private). The Pair dialog was checked against the real API with no
  device waiting.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - **gimbald: 51 (1 new):**
    - SetSharing writes the file and rebuilds, refuses bad JSON, and puts
      the file back after a failed rebuild;
    - SetSharingPassword is refused with folders off;
    - the password reaches `smbpasswd -s -a <caller>` on standard input
      only, with no rebuild, record or log of it;
    - empty and control-character passwords are refused.
  - **gm-core: 283 (8 new).** **gm-system: 45 (1 new):** Sunshine's state
    with the credentials, the rest kept.
  - **UI: 157 (1 new):**
    - the page from the stand-in;
    - keys added (bad and repeated ones refused), private files, removed;
    - SSH off through the job;
    - folders on and the sharing password (twice, through the job);
    - a folder shared, Can change, stopped;
    - remote desktop on (started, credentials);
    - a device paired (short and wrong PINs refused) and forgotten;
    - Sunshine's own settings;
    - the system keys note;
    - failures from the page and from the job;
    - the AI-off walk.
- **[observed] Step 0** (`step0-laptop.log`, `step0-vm.log`,
  `step0b-vm.log`, `step0c-sunshine.log`).
- **[observed] The build VM** (this tree and gimbal-nix with `sharing.nix`;
  autologin; a VM-only polkit rule so kyle's `gimbal.sharing` jobs ran
  without a password prompt; screenshots in `screens/`):
  1. **SSH off by build only** (`vm-1-ssh-off-eval.log`):
     - with `"ssh": false`, the built system has no sshd units and no
       port-22 rule;
     - folders and remote desktop on build Samba, wsdd, Sunshine's user
       service and gimbald's `GIMBALD_SMBPASSWD`.
  2. **Keys** (`vm-2-keys.log`, `m21-3`, `m21-4`):
     - a throwaway key pasted into Add a key… was saved 0600 in a 0700
       folder;
     - it logged in from the host;
     - after Remove it was refused.
  3. **Shared folders** (`vm-3-folders.log`, `m21-6`…`m21-17`):
     - on from the page; the sharing password set from the page (a
       generated test value, never logged), and Samba had kyle;
     - Public shared through Gimbal Files' folder picker;
     - read with the password; writing and no-password access refused;
     - Can change, then written;
     - opened through GVfs (Gimbal Files' route) with the password;
     - Stop sharing removed it.
  4. **Remote desktop** (`vm-4-desktop.log`, `m21-22`, `m21-23`, `m21-25`):
     - on from the page: Sunshine started on Mango with Mango's screen copy
       (`capture = wlr`) and the software encoder, its icon in Noctalia's
       tray;
     - the keyring prompt was cancelled, and the private file was used;
     - the page's credentials answered 200 on localhost;
     - from the VM's own network address, 403 (`origin_web_ui_allowed =
       pc`);
     - the Pair dialog waited for a device with Pair greyed out.
  5. **Off** (`vm-5-off.log`, `m21-27`): remote desktop off stopped
     Sunshine; folders off stopped Samba and wsdd.
  6. Change name… opened Time & language (`m21-29`); the system keys note
     (`m21-28`).
  - **Afterwards** (`restore.log`):
    - `sharing.json`, `/var/lib/samba`, Sunshine's settings, the password
      file and the test folder removed (an empty `~/.ssh/authorized_keys`
      the page made was left);
    - the test mouse unplugged;
    - the VM back on gimbal-nix `9800dbd` (its 0.29.0 system, no failed
      units);
    - synced and powered off; SSH stopped answering.
- **Not checked:**
  - **SSH off for real** (it would cut the VM's SSH); built only.
  - **Pairing a real Moonlight and streaming** (Kyle, on hardware).
  - **A share opened from another computer** (the VM's network is private;
    checked from the VM itself).
  - **The keyring keeping Sunshine's password** after a normal login (the
    VM logs in automatically, so its keyring is locked).

## Real hardware (Kyle)

1. **Laptop:**
   - Sharing shows Remote login on with your key;
   - turn Shared folders on, set a sharing password, share a folder;
   - open it from the desktop's Gimbal Files
     (`smb://kyle-framework.local/NAME`, user kyle and the sharing
     password).
2. **Laptop:**
   - Remote desktop on (the keyring keeps Sunshine's password if it asks);
   - Pair a device… and, on the desktop, Moonlight → kyle-framework; type
     the PIN it shows;
   - stream, then Forget.
