# M34: You choose remote desktop's sign-in

Built by Claude, Dec 10, 2026. Kyle: "Build M34". The brief is
`../gimbal-manager-prompts/M34-sunshine-own-sign-in.md`. Logs and
screenshots are in `../gimbal-nix-prompts/m34-logs/`.

Version: Gimbal Manager 0.42.0, LOCAL (not pushed or tagged; gimbal-nix
still pins v0.41.0). 0.41.0 went to M35.

## Why

Kyle turned Sunshine on from the welcome. Its page then asked for a user
name and password he never made. M21 (0.30.0) had made them itself: user
`gimbal`, a random password in the keyring, and a plain-text file when the
keyring couldn't take it. It also wrote its own password back over any
password the person set in Sunshine. Kyle: the person must choose their
own sign-in, because remote desktop gives total access from afar. No
password may be kept in a plain file.

## Step 0 (Sunshine 2026.914, isolated)

Sunshine ran in `unshare -rn` (loopback only, no system bus, so no Avahi)
with a scratch config, driven with curl. Log: `m34-logs/step0.txt`, script
`step0.sh`.

1. With no sign-in, `POST /api/password` with `newUsername`, `newPassword`
   and `confirmNewPassword` and **no** authentication creates one
   (200). It works at once, with no restart.
2. Once a sign-in exists, the same unauthenticated POST is refused (401).
3. Changing it needs the current sign-in as HTTP authentication **and**
   `currentUsername`/`currentPassword` in the body. A wrong current
   password gets 400 "Invalid Current Credentials"; mismatched new
   passwords get 400 "Password Mismatch".
4. Removing `username`, `salt` and `password` from the state file and
   restarting sends Sunshine back to step 1 (other keys are kept).
5. With no sign-in, API pages answer 307 (a redirect to its welcome page).

So M34 uses Sunshine's own API to create and change the sign-in. Sunshine
does the hashing. The state-file fallback wasn't needed.

## What was built

- **gm-core `sharing`**: `SunError` (Wrong / NoSignIn / Other) and
  `sun_answer` (status + body → result), `split_http`, `state_user`,
  `state_without_sign_in`, `check_sign_in` (user name: not empty, no `:`,
  at most 64 characters; password: typed twice, `users::strength` must call
  it good enough), the two `/api/password` bodies, and every dialog string
  (`SIGN_IN_TITLE`, `SIGN_IN_NOT_LOGIN`, the "Remote desktop …" labels, …).
  `sunshine_hash` is gone.
- **gm-system `sharing`** (SI3): removed `SUNSHINE_USER`, `random_text`,
  `sunshine_password`, `store_for_sunshine`, `state_with_credentials`, the
  plain-text fallback (`file_store`/`file_lookup`) and the 401 rewrite in
  `api()`. New:
  - `SignIn` (its `Debug` hides the password);
  - `create_sign_in`, `change_sign_in` and `check` through the API;
  - `clear_sign_in`, the only writer of Sunshine's state file, which only
    removes the sign-in and restarts Sunshine;
  - `remembered`, `remember` and `forget_remembered` in the keyring
    (`service gimbal-remote-desktop account <name>`, label "Remote desktop
    sign-in", never a file);
  - `drop_old_password_file`, run at start: it deletes the 0.30–0.41
    plain-text file, moving its password to the old keyring entry first
    only so SI6 can tell;
  - `made_for_the_person` and `remove_old` for SI6.

  `request()` reads the HTTP status (`write-out`) and never changes
  Sunshine to get in.
- **gm-ui `remote_signin`** (new): the shared sign-in dialog and `Sun`, which
  reaches Sunshine through gm-system or the stand-in.
  - The dialog has three kinds: Create (SI1, `replace` for "Forgot it?" and
    SI6), Change (SI4) and Ask (SI5). Its wording is the brief's.
  - The user name starts empty and "Remember in my keyring" starts off.
- **Sharing page**:
  - SI1: the switch asks for a sign-in before `SetSharing` when Sunshine has
    none. Cancel puts the switch back and nothing runs. Create keeps the
    choice and makes the sign-in once Sunshine has started.
  - A "Remote desktop sign-in" row shows the name with Create… or Change….
  - SI6's warning row ("Gimbal Manager chose this sign-in for you",
    Choose…).
  - SI5: "Type the remote desktop password to see paired devices" with
    Type… when the password isn't known. The page never asks on its own.
    Pair a device… and Forget ask when needed.
  - A wrong password (401) is forgotten, and taken out of the keyring if it
    came from there.
  - The password is held in memory only while the window is open.
- **Welcome** (SI2): with Sunshine ticked and no sign-in, the dialog comes
  before any install. Cancel unticks Sunshine and installs the rest. Create
  makes the sign-in after Sunshine starts. A failure marks Sunshine's row
  with the reason.
- **Settings search**: "Remote desktop sign-in" (also found by password,
  user name, change, forgot).
- Version 0.42.0 (`Cargo.toml`, `Cargo.lock`).

One change from the brief: remembered passwords use `service
gimbal-remote-desktop`, not `gimbal-sunshine`. That keeps the new entry
apart from the old one, so a person who picks the user name `gimbal` isn't
mistaken for a Manager-made sign-in.

## Verified

- `scripts/check.sh`: passes (fmt, clippy `-D warnings`, the tests on a
  private display, release build, cargo deny). Logs `m34-logs/check-2.txt`
  and `check-3.txt` (final code). gimbald 61, gm-core 379, gm-system 59,
  UI 198.
- `searching_opens_the_page_at_the_setting` (Settings search scrolling to
  Appearance's "Corner roundness") is flaky, and was before M34:
  - It failed in 2 of the 3 full checks (`check.txt`, `check-3.txt`).
  - Three full UI runs each: the M34 code failed it once
    (`m34-logs/ui-x3.txt`), and an export of the released 0.41.0 code also
    failed it once (`ui-x3-v0.41.0.txt`).
  - M33's notes saw it too. It waits a fixed 100 ms after a search, so a
    busy run misses it. Not touched here.
  - Everything else passes. `check-3-rest.txt` has the final code's fmt,
    clippy, release build and cargo deny.
- New tests (they need the new code, so none can pass on 0.41.0):
  - gm-core: `sign_in_from_step0` (Step 0's answers read right; state file
    without the sign-in keeps paired devices; bodies) and `sign_in_checks`.
  - gm-system: `a_sign_in_never_shows_its_password`,
    `the_old_plain_text_file_is_deleted`, and
    `no_password_is_made_or_written`. The last one reads gm-system's own
    source: none of the removed functions are left, and the only functions
    that write files are `write_keys` and `clear_sign_in`.
  - UI: `remote_desktop_asks_for_its_own_sign_in` (wording, labels, empty
    user name, Remember off, each check's error, Cancel = off with nothing
    started, Create with Remember → `sunshine start`, `sunshine sign-in`,
    `keyring store`, no password in the calls);
    `remote_desktop_password_is_asked_for_and_can_be_remembered`;
    `remote_desktop_sign_in_is_changed_or_replaced`;
    `a_sign_in_gimbal_manager_made_is_flagged_and_replaced`;
    `the_welcome_leaves_sunshine_out_when_its_sign_in_is_cancelled`; and
    the M21 sharing test and the welcome Sunshine test updated for the
    dialog.
- **Live check** with the real release build and the real Sunshine
  2026.914. Log `m34-logs/live.txt`, screenshots `1-…` to `13-…`. It ran
  apart from Kyle's own Sunshine, keyring and system, in scratch folders
  under `/tmp/gimbal-m34-live`:
  - Sunshine and Gimbal Manager ran in `unshare -rn` (loopback only, no
    system bus, so gimbald and Avahi were unreachable).
  - A stand-in `systemctl` started and stopped only that Sunshine.
  - A private session bus that starts no services, a scratch
    gnome-keyring unlocked with a password made for the run, and Broadway
    `:7`.

  Steps:
  1. Seeded the 0.30–0.41 leftovers: Sunshine signed in as `gimbal`, the
     old keyring entry, and the plain-text file. At start Manager deleted
     the file. Sharing showed the warning row (screenshot 1).
  2. Choose… → the Create dialog with "The old sign-in is removed; paired
     devices stay paired." (2). A new sign-in with Remember ticked (3, 4):
     Sunshine's log shows the restart, "Open the Web UI to set your new
     username", then "New credentials have been created". The state file's
     user is the new one, the old keyring entry is gone, and the new one is
     under `gimbal-remote-desktop`.
  3. Change… (5): a wrong current password gave "That isn't the remote
     desktop password." (6). The right one changed it: Sunshine's API then
     refused the old password (401) and took the new one (200). Remember
     was unticked, so the remembered password was removed.
  4. Restarted Manager: "Type the remote desktop password to see paired
     devices", with no ask on its own (7). Pair a device… asked (8); a wrong
     password was refused (9); the right one with Remember opened the Pair
     dialog, which reached Sunshine ("Waiting for a device…", 10).
  5. Restarted again: paired devices shown with no ask, from the keyring
     (11).
  6. With Sunshine stopped and no sign-in, turning the switch on opened the
     Create dialog first (12). Cancel left it off and Sunshine was never
     started (13).

  No password appeared in Manager's log or the stand-in's. Everything was
  stopped by PID afterwards. No process was left with the run's
  environment, and `pgrep -x gtk4-broadwayd` was empty.
- Two problems found live, fixed and covered by tests:
  - A refused current password emptied the new-password fields too; now
    only the current one is emptied.
  - After the password was asked for through Pair a device…, the "Type the
    remote desktop password" row stayed until the next refresh; it now
    goes at once.

## Not checked

- The switch's Create all the way through on a real system. gimbald was
  unreachable on purpose; the UI tests cover the order (SetSharing →
  Sunshine starts → sign-in made).
- The welcome with the real gimbald (UI test only).
- Real Moonlight pairing with a PIN (no device), as in M21.
- Kyle's own desktop: after the release, Settings → Sharing should show the
  warning row there (his sign-in is the `gimbal` one Manager made at 06:29,
  with the old keyring entry). Choose… replaces it.
