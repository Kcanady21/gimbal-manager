# M13: Settings → Printers

Built by Claude, Dec 6, 2026. Kyle: "Build as written" (PR3 and PR5 as
written). The brief is `../gimbal-manager-prompts/M13-printers.md`. Logs and
screenshots are in `../gimbal-nix-prompts/m13-logs/`.

Version: Gimbal Manager 0.22.0, released Dec 6 (Kyle: "Release 0.22.0"): tag
`v0.22.0` at `0b80ffb`; gimbal-nix main=stable=`ecc213d` (`printing.nix` with
ipp-usb) with `m13-logs/deploy-release.log`, `publish-cache-ecc213d.log`.

## What was built

### gm-core: `printers.rs`

- **What CUPS says, in words.** It reads `ipptool -c`'s CSV, quoted fields
  included.
  - **Printers:** their own name (make and model when the queue's info is
    only the queue name, as cups-browsed's are), the state, and state reasons
    ("Out of paper", "Paper jam", "Ink or toner is low", "A door or cover is
    open", "Can't be reached", "Needs a driver that Gimbal doesn't
    include").
  - CUPS's state message is read too: while it keeps trying a printer that's
    gone, it says so only there.
  - Ink or toner levels ("80%", "Some left", "Unknown").
  - Paper sizes as "A4", "Letter", "Envelope #10", "4 × 6 in photo", or the
    size itself; sides, color and quality in words.
- **Jobs:** yours with their names. Others' say "Someone else's document",
  since CUPS keeps their names private.
- **A person's choices** from `lpoptions`, and the `-o` arguments for what
  changed.
- **Adding by hand:** an address typed by hand made into `ipp://HOST/ipp/print`
  (or a whole `ipp://`/`ipps://` one kept), queue names CUPS takes, and
  `ippfind`'s found printers.
- Whether an answering printer prints without a driver (`pwg-raster`,
  `urf` or PDF).

### gm-system: `printers.rs`

- **Reading CUPS, as the user, in the C locale.** `ipptool` with test files
  for `CUPS-Get-Printers` and `Get-Jobs` (with `requesting-user-name`, so
  your own jobs show their names), and `lpstat -d` for the default.
- **Your own choices:** `lpoptions -d` (the default) and `lpoptions -p NAME
  -o …` (paper size, sides, color, quality).
- **Test page and your jobs:** CUPS's test page with `lp`; your own jobs
  cancelled with `cancel`.
- **Finding and asking:** `ippfind` for printers on the network, and
  `ipptool` `Get-Printer-Attributes` to ask an address what it is.
- **cups-pk-helper over D-Bus** (with its polkit): `PrinterAdd` with CUPS's
  `everywhere` model, then enabled and accepting jobs, since it leaves a new
  printer stopped (step 0); `PrinterDelete`, `PrinterSetEnabled`, and
  `JobCancelPurge` for others' jobs.

### Gimbal Manager: `printers_page.rs`

- **Settings → Printers**, after Bluetooth, and `--printers`.
- **The list:** each printer with its state, "Default", and documents
  waiting. "No printers yet" when there are none, and **Add a printer…**.
  It's read every 3 s while shown.
- **A printer's dialog:**
  - Use as default (or "Your default printer");
  - Print a test page;
  - ink and toner with bars;
  - waiting jobs with Cancel;
  - **Your choices**: paper size, sides, color, quality, each shown only
    when the printer has a choice;
  - Pause or Resume;
  - Remove, with a question first.
- **Add a printer:**
  - the printers found on the network and not added;
  - **By address**: asked first, so the words say when nothing answered,
    when it isn't a printer Gimbal can use, or when it needs a driver;
  - "… was added." as a toast.
- The package's wrapper adds CUPS's tools to the path and names CUPS's
  test page (`GIMBAL_CUPS_TESTPRINT`).

### gimbal-nix: `printing.nix` (new, in desktopModules)

- CUPS, cups-browsed and Avahi, as before (moved from `laptop.nix`, where
  they already applied to every profile).
- **ipp-usb** (PR5): a driverless USB printer works like a network one. Its
  service starts when such a printer is plugged in.

## Different from the brief, or found while building

- **Administrators aren't asked for a password** to add, remove or pause a
  printer. NixOS's printing module adds a polkit rule: members of wheel get
  cups-pk-helper's `all-edit` without one (step 0). A standard person is
  asked for an administrator's password.
  - The page says "may ask for an administrator's password".
  - **Kyle's call** whether Gimbal should take that rule away. It's in
    NixOS's own module, so it would mean overriding its polkit text.
- **No ink levels from the VM's test printer.** `ippeveprinter` refused the
  attributes file for them. The UI tests cover ink; the laptop's Canon is
  the real check.
- **Found in the VM, fixed:**
  - the two two-sided choices were cut off at the same place ("Two-sided,
    flip on th…"). They're now "Two-sided (long edge)" and "(short edge)";
  - a one-page test page showed "Printing, page 3" (CUPS counts sides).
    A job now says "Printing";
  - a printer that had gone away showed "Printing". CUPS keeps it
    "processing" with no reason and says so only in its message, which is
    now read: "Can't be reached";
  - the search spinner kept turning after the search had finished.
- **Remove's question** says a network printer may come back by itself.
  cups-browsed adds what it finds.

## Checks

- **[observed] `scripts/check.sh` passes** (`m13-logs/check.log`).
  - **gm-core: 221.** CSV quoting; printers in words (states, reasons, the
    message, names, ink, paper sizes); jobs; a person's choices and their
    `lpoptions` arguments; addresses, queue names, found printers, the
    default, driverless.
  - **UI: 138**, 3 new:
    - the list with states, the default and ink; a test page and your job
      cancelled; someone else's job refused without the password, then
      cancelled;
    - a printer's choices (saved, read back), pause and resume, remove;
    - adding from the found list and by address: a bad address, nothing
      answering, a printer that needs a driver, refused without the
      password, then added.

    The AI-off walk passes with the page in it.
- **[observed] Step 0** (`step0-vm.log`, `step0b-vm.log`,
  `step0-laptop.log`):
  - `ipptool`'s CSV gives everything the page needs;
  - `requesting-user-name` shows your own jobs' names;
  - cups-pk-helper's `PrinterAdd` with `everywhere` works, then the printer
    has to be enabled;
  - NixOS has `services.ipp-usb`;
  - the wheel polkit rule (above).
- **[observed] The build VM**, with a virtual printer (`ippeveprinter`,
  two-sided and slow) advertised through Avahi (VM-only publishing):
  1. **Found and listed** (`vm-1-found.log`, `screens/m13-1`):
     cups-browsed added it within 30 s, and the page showed "Gimbal Printer ·
     Ready".
  2. **Default** (`vm-2-default.log`): Use as default wrote kyle's
     `~/.cups/lpoptions`. `lpstat -d` named it, and `lp` with no printer
     named went to it.
  3. **Choices** (`vm-3-choices.log`): A4 and two-sided (long edge) saved
     as kyle's, and kept after the app restarted.
  4. **A test page** (`vm-4-test-page.log`, `screens/m13-7…8`): listed
     under "Waiting to print", cancelled with Cancel. The job carried A4 and
     two-sided.
  5. **Pause and Resume** (`vm-5-pause.log`): `lpstat` said disabled
     ("Paused"), then idle; no password (kyle is in wheel).
  6. **By address** (`screens/m13-10…11`): a second virtual printer with no
     adverts, `localhost:8632`, was asked first and added as "Office Laser
     200", Ready.
  7. **Gone** (`vm-6-gone.log`, `screens/m13-17`): with that printer
     stopped and a job sent, the row said "Can't be reached · 1 document
     waiting" (after the fix).
  8. **Remove** (`vm-7-remove.log`): asked first, then gone with its job.
  9. **Nothing at an address** (`screens/m13-19`): "Nothing answered at
     that address."
  - Afterwards: the virtual printers, their queues and kyle's `lpoptions`
    removed, the test mouse removed, the VM back on gimbal-nix `df9d657`
    (0.21.0) (`restore.log`, `deploy-normal.log`). It wasn't powered off:
    `lpstat` exits with an error when there are no printers, which ended that
    command before `poweroff`. Found at the release, powered off then.
- **Not checked:**
  - **A standard person's password prompt** for adding or removing. Kyle is
    in wheel; the UI tests cover the refusal's words.
  - **GTK's print dialog picking the default by itself.** `lp` did, and
    GTK reads the same `lpoptions`.
  - **Ink levels from a real printer**, and **a USB printer through
    ipp-usb.**

## Real hardware (Kyle, on the laptop)

1. The Canon G3070: listed, with its ink levels if it reports them; **Use
   as default**.
2. A test page, then a document from Gimbal Text (its print dialog should
   pick the Canon by itself).
3. Optional: a USB printer, if one's around.
