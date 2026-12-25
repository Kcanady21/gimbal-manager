# M55: mark a system as known good

Brief: `../gimbal-manager-prompts/M55-known-good-systems.md` (Dec 24, 2026). Kyle: "Release then
build." Built the same day by Claude (Opus 5.6) on 0.78.0. Released as 0.79.0 (at the end),
together with gimbal-nix's `gimbal` command: an older `gimbal-client` doesn't know `good`.

**[observed]** = run or measured. **[read]** = read in the source.

## What it does

- **Update now** and **Keep my current kernel and update** ask "Update Gimbal OS?", with one check,
  off every time: "Mark the system you have now as known good first". The mark is made first; if
  that fails, nothing is updated and the reason is shown.
- **Settings → History → Earlier systems** has a star on every system. A marked one says "Known
  good" beside its date. Marking and unmarking takes a few seconds and no password for an
  administrator.
- **The boot menu** has a group "Known good systems" right under the top entry.
- **Settings → Storage** says which are marked, how much only they use, and leads to History.
  "Remove earlier systems" leaves them.
- **A terminal:** `gimbal good`, `good NUMBER`, `good --remove NUMBER`, `back --good`, "(known
  good)" in `back --list`, and `gimbal update` asks the same question (Enter = no). `--mark-good`
  and `--no-mark` answer it. Without a terminal it isn't asked.

## How a mark is kept

Three things, all made and removed by `gimbald/src/known_good.rs`:

1. a system profile of its own, `/nix/var/nix/profiles/system-profiles/known-good-N`: it keeps the
   system through every cleanup, and nixpkgs' boot menu script lists it;
2. `/var/lib/gimbal/known-good/N/`: the system's record with its copies of the settings files;
3. `/nix/var/nix/gcroots/gimbal/known-good/N/`: the files of the imported apps it had.

2 and 3 aren't in the brief. The brief keeps N's usual record. But the system someone marks before
their first update with this feature has a gimbald that doesn't know marks. After going back to it,
its next job would delete the record of every system whose own link is gone, the marked one's too,
and going back a second time would lose the settings.

`gm_core::generations` has the rules, which the window, the terminal and gimbald share: `marks`,
`kept` (the profile's systems and the marked ones), `having` (which system "you have now"),
`offer`, `gives_up` (whose mark goes), `only_marked`, `newest_marked`.

## Where it differs from the brief

- **`SetKnownGood(u generation, b on, u instead)`** has a third argument: the mark that gives way
  to a fourth. One job adds the new mark and drops the old one, and writes the menu once; two jobs
  could lose the old mark and then fail.
- **A mark is matched by the system, not its number.** Going back to a marked system gives it a new
  number; it's still marked, and says so.
- **The oldest mark** is the one on the oldest system, not the one made first.
- **Removing a mark asks first** when only the mark keeps that system, since it's gone then. Marking
  a fourth asks too, naming the one that gives way.
- **History shows a star**, not two text buttons: there was no room beside "Go back to this…" and
  "Changes". The words are its tooltip and what a screen reader says.

## Found on the way, and fixed

- The boot menu's top entry had no number after any go-back, since two entries start the same
  system: nixpkgs' script leaves it out then. It's now found by the store path in the entry.
- Entries of a system profile somebody made themselves were renamed as if they were the system's
  own numbers. They're left alone now, as M27 meant. **[read]**
- A go-back whose original system was cleaned up was called "Changed outside Gimbal Manager" in the
  menu, and History gave it a date from 1970. It tells its own story now. **[read]**
- "This undoes" says when it isn't everything, because the cleanup removed systems in between.

## Checked

- **[observed]** `nix build .#checks.x86_64-linux.known-good` (new, about 2 min): a virtual machine
  with the real Limine, `nix-env`, store, polkit and gimbal-nix's menu hook.
  - System 1 is marked after an update brought another Linux and before the restart: the offer is
    for 1, the one that was started. An administrator needs no password; the other account gets
    "Not allowed".
  - The computer restarts into system 3 and a real `nix-collect-garbage --delete-older-than 14d`
    takes 1's link. Then its record and roots are removed too, as an older gimbald would, and
    garbage is collected again. System 1 and its app's file are still there.
  - It **starts from its entry in the menu**. `gimbal-client back --good` then makes it the default,
    with its `apps.json` and its app's root.
  - `nix-collect-garbage -d`, the harshest cleanup, leaves a marked system 3. Without its mark it's
    gone from the menu and, after the next collection, from the store. The computer still starts.
- **[observed]** `checks.gimbald` still passes.
- **[observed]** The menu on real files: nixpkgs' own `limine-install.py` run in bubblewrap for
  made-up systems (`crates/gm-core/testdata/bootmenu`, `make.sh`) with one, two and three marks, the
  system in use marked, a specialisation and somebody's own profile. Every kernel, hash and command
  line stays with its entry, byte for byte, and a second run changes nothing.
- **[observed]** The same for Kyle's 90 systems, his boot settings and records, three of them marked
  (72 without its own link, 88, and 90, the one in use), into a scratch folder. Three Linux versions
  took 151 MB; his start partition has 1 GB.
- **[observed]** The terminal, through a pseudo-terminal against a real gimbald on a private bus:
  the question, yes, no and Enter, no question without a terminal, a fourth mark, the system from
  before a restart, `good`, `good N`, `good --remove N`, `back --good` with and without marks.
- **[observed]** The window on a private display, with pictures of the question (plain, before a
  restart with three marks, already marked), the list, both confirmations and Storage's question.
- **[observed]** Every step of `scripts/check.sh`: fmt, clippy, the tests (1,557 passed, 3 ignored;
  0.78.0: 1,536 and 3), the release build, `cargo deny`. gm-ui ran in six parts side by side, each on
  a private headless Mango.
- **[observed]** Kyle's system builds with both repos' commits. Not switched to.
- **[observed]** What only a mark uses takes half a second to work out with his 90 systems.

A trap for the next such test: a derivation whose builder ends in `cp` is killed now and then
("signal 9"). `cp` closes its output before it exits, and Nix kills what still runs once a build's
output is closed. End it in the shell.

## Not checked, and limits

- **Nothing was tried on Kyle's installed system**: no mark, no update, no restart.
- A marked system from before 0.79.0 brings its own older Gimbal Manager. After going back to it,
  the boot menu shows the marks as nixpkgs names them ("Gimbal OS profile 'known-good-89'",
  "Generation 1") from its first change on, and History there has no stars. The marks and their
  records stay, and all is back with the next update.
- With secure boot the menu's names aren't changed (M27), so the marks have nixpkgs' names there.
- "How much only they use" counts what no other kept system needs. It's near zero for a fresh mark
  and grows as the others are cleaned up.

## What Kyle checks after the release

1. Update now shows the question. Mark, update, and find the system under "Known good systems" in
   the boot menu.
2. Start that entry, then Settings → History → Keep this system.
3. `gimbal back --good` from a text console (Ctrl+Alt+F3).

## Released

Released Dec 24, 2026 as 0.79.0 (Kyle: "Release everything"): tag `6dfd7a1`, gimbal-nix main =
stable = `b4714fd`, cache `760f50c` (verified). On the tagged commit: 1,557 tests pass, 3
ignored; fmt, clippy, the release build, `cargo deny` and the three VM checks pass. Before `stable`
moved, Kyle's whole system was built and all 26 checks of gimbal-nix passed. Not yet tried on an
installed system.
