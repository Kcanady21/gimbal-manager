# The Library's messages can be copied (Kyle, Dec 24)

Kyle: "why can't I copy any text on the library page? I had to type in the error here
manually because I couldn't select and copy."

## What was wrong

GTK draws text as unselectable unless the app asks for it, and the Library never asked,
except for the Details log. A failed job's reason (the red line in its dialog) and the
same text at the top of the page behind it couldn't be selected.

## What changed

1. A failed job's reason in the progress dialog (`finish_progress`, `apps_page.rs`), for
   every job, not only Maya's. It becomes selectable when the job fails, not while it runs.
2. The message at the top of the Library (`page.note`).
3. The Installing rows' second line ("Didn't install: …").
4. The Gimbal OS rows: version, the check's result, what's prepared, the kernel and
   space warnings, firmware (`library_page.rs`).
5. `window::build` turns off GTK's `gtk-label-select-on-focus`: GTK selects a selectable
   label's whole text whenever it gets the focus, so a reason could open highlighted (a
   test run caught it). This covers the app's older selectable text too.

**Left as it was:** the installed apps' own rows. A click anywhere on one opens the app's
page, and selectable text would swallow that click. The app page's description could
already be copied. The "didn't build" row opens its details on a click; those could too.

## The error itself

Not Gimbal Manager's: `gimbal-maya` (gimbal-nix `e15e9b8`) sent Maya's updater a request
without the offer Maya 1.2.35+ wants back.

## Checked

- `a_failed_maya_update_keeps_its_reason` selects the whole reason in the dialog and on
  the page, and checks that getting the focus doesn't select it.
- fmt, clippy, the release build and `cargo deny` pass; every other crate's tests pass. The
  380 UI tests ran in six shards at once (56 s): 378 passed, 1 is ignored, and
  `an_outside_change_keeps_the_open_page_dialog_and_scroll` timed out under that load. Alone
  it passed 5 of 5 here and 5 of 5 on the build from before this change.
- A look at the real app on a private headless Mango: the Library opens as before, nothing
  highlighted. Selecting with a real mouse is left for Kyle's desktop.

## Released

Released Dec 24, 2026 as 0.77.0 (tag `b49c200`, gimbal-nix `8771750`), rebased onto M53 as
`1b04cf9`. On the tagged commit all 382 UI tests passed (six shards, 47 s), 1 ignored.
