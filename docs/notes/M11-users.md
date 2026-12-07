# M11: Settings → Users

Built by Claude, Dec 6, 2026. Kyle: "system changes should require admin
password. otherwise everything else sounds fine" (UA6 and UA2 as written).
The brief is `../gimbal-manager-prompts/M11-users.md`. Logs and screenshots
are in `../gimbal-nix-prompts/m11-logs/`.

Version: Gimbal Manager 0.20.0, released Dec 6 (Kyle: "Keep the handoff as
is, release 0.20.0"): tag `v0.20.0` at `6012911`; gimbal-nix
main=stable=`bb22fa6` (`users.nix`, the shared desktop modules) with
`m11-logs/deploy-release.log`, `publish-cache-bb22fa6.log`.

## What was built

### gm-core: `users.rs`

- **`users.json`**, schema 1:
  - your name (the main account's);
  - the people added here (username, name, administrator or not);
  - automatic login.

  It's read, written, checked and described in words: "Added Bea Test
  (standard)", "Bea Test is now administrator", "Renamed …", "Removed …",
  "Your name: …", "Automatic login: kyle".
- **Usernames** as NixOS and `useradd` allow, made from a name, not reserved
  or taken by the system; names without `: " \ $` or a backtick.
- **Password strength** in words: "Too short: use at least 8 characters",
  "Too easy to guess" (common passwords or the username), Fair, Good,
  Strong. `Secret` never prints its contents.
- Accounts, who can't be removed and why (yourself, the last administrator,
  someone logged in), fingers in words, fprintd's enroll results and
  `passwd`'s answers in words.
- `users.json` joins H1's files.

### gimbald: `SetUsers(s json, h passwords, as delete_homes, as expire)`

- Polkit `io.github.kcanady21.gimbal.users` (an administrator, kept a few
  minutes).
- Passwords come on a file descriptor, one `username:password` per line,
  never in the JSON, argv or a log.
- **Refusals:**
  - removing yourself or someone logged in;
  - deleting the files of someone who isn't being removed;
  - adding someone who already has an account;
  - a password for someone Gimbal didn't add.
- **Then:** writes `users.json`; rebuilds when it changed (a failed rebuild
  puts the old file back); runs `chpasswd` on standard input; deletes a
  removed person's home when asked (only a real folder, never a link).
- History records it without passwords ("Set a password for bea").

### gm-system: `users.rs`

- The accounts: `/etc/passwd` (uids 1000–29999 with a login shell),
  administrators from wheel, who is logged in from `loginctl`.
- **Your picture:** copied to `~/.face`, and AccountsService's `SetIconFile`.
- **Your password:** `passwd` run as you in a pseudo-terminal (`script`),
  the passwords written to it, never to argv or a file.
- **Fingerprints:** fprintd's D-Bus API (claim, enroll with its progress
  signals, list, delete, release).

### Gimbal Manager: `users_page.rs`

- **Settings → Users** after Power, and `--users`.
- **You:**
  - your picture (Change picture…, Gimbal Files' chooser);
  - your name;
  - Password ("Your keyring's password changes with it"): current, new
    twice, strength;
  - **Log in automatically**, with UA5's words.
- **Fingerprints**, shown when there's a reader: the fingers, **Add a
  finger…** with "Touch the sensor…" and progress, **Remove all fingers**.
- **Other people:**
  - each with picture, name, "Administrator · username" or "Standard ·
    username", and "logged in now" when they are;
  - **Add someone…**: name, username made from it, Administrator, password
    twice;
  - a person's dialog: Administrator, **Reset password**, **Remove** with
    "Keep their files" (on by default) and a confirmation that says what
    happens to them.
- The main account (the installer's) always stays an administrator.

### gimbal-nix

- **`users.nix`** (new, in desktopModules), reading `users.json` through
  `usersFile` (installed systems; none for the VM and the ISO):
  - **your name:** `mkOverride 90` over the installer's `description`;
  - **other people:** normal users (networkmanager, video, render; wheel for
    administrators), each with a home-manager user so they get the Gimbal
    desktop;
  - **automatic login:** greetd's `initial_session`;
  - **`passwd`'s PAM stack:** gnome-keyring, with `pam_unix` "required"
    instead of "sufficient".
- **`desktop/mango.nix`, `desktop/noctalia.nix`:** the desktop's home-manager
  modules are now `home-manager.sharedModules`. Every home-manager user gets
  them. The installer's user's home generation is the same derivation as
  before (`4m1l1zgn…-home-manager-generation.drv`, HEAD and this tree
  evaluated in the VM).
- **`power.nix`** (M9's): logind's `reloadTriggers` became `restartTriggers`.
  nixpkgs sets `reloadIfChanged` on logind, so it still reloads, and the
  warning every rebuild printed (in the page's Details too) is gone.

## Different from the brief, or found while building

- **Your name goes through gimbald, not AccountsService.**
  - Step 0: with `mutableUsers`, every switch puts the declared
    `description` back.
  - So the name lives in `users.json`, and changing it asks an
    administrator's password and rebuilds.
  - Someone added here changes their own entry; an account Gimbal didn't
    add gets "isn't changed here".
- **No "they choose it at their first login" (UA3's `chage -d 0`).**
  - In the VM, Noctalia's greeter answered a person with an expired password
    with `pam_acct_mgmt: NEW_AUTHTOK_REQD`: it can't ask for a new password,
    so they couldn't log in at all (`screens/m11-20-greeter-expired.png`).
  - The page doesn't offer it. The Add dialog says "Tell them their
    password. They can change it in Settings → Users."
  - gimbald still can (`expire`, tested), for when a greeter can.
  - Kyle, Dec 6: "Keep the handoff as is". A passwordless first login
    was discussed and not chosen.
- **Other people get the Gimbal desktop.** Not in the brief, found in the
  VM: the desktop (Mango's config, Noctalia's settings, the shortcuts) was
  home-manager config for the installer's user only. A second person got
  bare Mango, "Failed to open config file" and no shell
  (`screens/m11-21-bea-no-desktop.png`).
- **The `passwd` stack:** `pam_unix` is "sufficient" in NixOS's stack and
  ended it before the keyring module, so the keyring kept the old password
  (step 0). It's "required" now, as Debian's `common-password` does.
- **No NetworkManager-style agent of our own** (n/a here).
- **Found in the VM, fixed:**
  - gimbald couldn't start `chpasswd`: shadow wasn't on its unit's PATH
    (`screens/m11-12-chpasswd-missing.png`). `nix/gimbald.nix` adds it.
    A failure there now says "The people were saved, but a password
    couldn't be set." with the error under Details;
  - after a name change, the entry kept showing its apply button (the
    page's own refresh counted as an edit);
  - **Reset password** gave no sign it worked (the page's note is under the
    dialog). The dialog now says "Bea Test's password was reset. Tell them
    the new one.";
  - a second person's "Your name" went to the main account's name in
    `users.json` (in the code, seen while checking as Bea; a UI test now
    covers it).
- **Seen, not changed:**
  - Noctalia's greeter lists usernames, not names. Its lock screen has no
    picture; its greeter shows it (D17).
  - Noctalia's polkit prompt doesn't say whose password it wants: for a
    standard person it's an administrator's (`user=kyle` in the journal).
    The page says so above Other people.
  - **The greeter stopped drawing and taking keys after a switch made
    while it was on screen.** `systemctl restart greetd` brought it back.
    Not investigated: the page's rebuilds happen while someone is logged
    in.
  - If a password can't be set after a successful rebuild, the job fails
    and that generation has no History record (seen with the missing
    `chpasswd`).

## Checks

- **[observed] `scripts/check.sh` passes** (`m11-logs/check.log`).
  - **gm-core: 204.** `users.json` both ways and its checks, changes in
    words, usernames from names, strength, fingers and fprintd's results,
    `passwd`'s answers.
  - **gimbald: 46.** SetUsers adds people, sets passwords from the fd
    through a stand-in `chpasswd`, makes one an administrator and removes
    them with their files deleted; refusals; a failed rebuild puts the file
    back.
  - **UI: 132**, 5 new:
    - you: name, a bad name, automatic login;
    - your password: mismatch, short, a wrong current one, success;
    - others: add (weak password refused), administrator, reset, remove with
      files deleted, with no password recorded;
    - fingerprints added and removed;
    - someone else renaming themselves.

    The AI-off walk passes with the page in it.
- **[observed] Step 0** (`step0-vm.log`, `step0-laptop.log`), as recorded in
  the brief's decisions.
- **[observed] The build VM**, installed-style (`users.json` read), test
  passwords made there; kyle's real hash and keyrings backed up first:
  1. **Your password in the page** (`vm-1-password-keyring.log`,
     `screens/m11-2…5`): "Good", changed; the journal said
     `gkr-pam: changed password for login keyring`. Logged out, logged in at
     the greeter with the new one: "unlocked keyring", no prompt, the login
     collection `Locked false`.
  2. **Your name** (`vm-2-name.log`, `screens/m11-6…8`): polkit's prompt with
     the users action's words; `users.json`, GECOS and AccountsService all
     "Vm Tester"; kept after two more rebuilds; History "Your name: Vm
     Tester."
  3. **A second person** (`vm-3-add.log`, `vm-4-bea.log`, `screens/m11-9…28`):
     - added as standard: in passwd with the groups, home made,
       AccountsService lists them;
     - the password failure above; after the fix, Reset password set it
       (History "Set a password for bea…");
     - the expired-password lockout above;
     - after the shared-desktop fix, Bea logged in at the greeter (picked
       from its list) to the full Gimbal desktop;
     - in her Gimbal Manager, Add someone… asked for a password, refused
       hers (`authentication failure … user=kyle`) and Cancel said "Not
       allowed: the password wasn't given, or this account can't change the
       system." (`screens/m11-25…27`);
     - made administrator (wheel), then removed with files kept: gone from
       passwd and AccountsService, `/home/bea` kept, her home-manager unit
       gone (`vm-6-admin-remove.log`, `screens/m11-36…40`).
  4. **Fingerprints** with fprintd's virtual device (`vm-5-fingerprints.log`,
     `screens/m11-30…35`): the section appeared; Add a finger… asked fprintd's
     own polkit question, then "Touch the sensor…", "Good. Lift your finger
     and touch the sensor again." with progress; "Right index finger"
     listed and stored; Remove all fingers emptied it.
  5. **Automatic login** (`vm-7-autologin.log`, `screens/m11-41…44`): on
     (greetd's `initial_session` for kyle); a cold start logged in with no
     password, and the keyring asked once (cancelled), as the switch says;
     off again (no `initial_session`).
  6. **Your picture** (`vm-8-picture.log`, `screens/m11-45…49`): picked in
     Gimbal Files' chooser; `~/.face` and AccountsService's
     `/var/lib/AccountsService/icons/kyle`; the page's avatar and **the
     greeter** show it; the lock screen has no picture.
  - Afterwards: kyle's original password hash (checked equal) and keyrings
    back, the test people, picture, fingers, pointer rule and virtual
    reader removed, the VM back on gimbal-nix `2f5c7a9` (0.19.0) and powered
    off (`restore.log`, `deploy-normal.log`).
- **Not checked:**
  - **Removing someone with their files deleted** in the VM (the gimbald
    and UI tests cover it; the VM's `/home/bea` was removed by hand).
  - **gimbald's NixOS VM test** (`checks.gimbald`) after `nix/gimbald.nix`
    gained shadow (the build VM ran the module itself).
  - A second person's own password change and keyring (the same code as
    yours).

## Real hardware (Kyle, on the laptop)

1. Change your password in the page, log out and in: no keyring prompt.
2. Add a finger with the real reader; unlock the lock screen with it.
3. A picture: the greeter shows it (the lock screen has none).
4. Optional: add a standard person and log in as them once (their own
   desktop), then remove them.
