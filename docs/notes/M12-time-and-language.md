# M12: Settings → Time & language

Built by Claude, Dec 6, 2026. Kyle: "Build as written" (LT4 and LT5 as
written). The brief is `../gimbal-manager-prompts/M12-time-and-language.md`.
Logs and screenshots are in `../gimbal-nix-prompts/m12-logs/`.

Version: Gimbal Manager 0.21.0, released Dec 6 (Kyle: "Release 0.21.0"):
tag `v0.21.0` at `afe60ad`; gimbal-nix main=stable=`df9d657` (`computer.nix`,
the runtime time zone) with `m12-logs/deploy-release.log`,
`publish-cache-df9d657.log`.

## What was built

### gm-core

- **`locales.rs`:** glibc's locale sources read directly (in glibc itself,
  so on every system):
  - `copy` followed, and `<U00E4>` and escapes decoded;
  - the list of `ll_CC` locales, named in English (`language`, `territory`)
    and in themselves (`lang_name`, `country_name`);
  - a locale's formats: date and time formats, day and month names, AM/PM,
    the first weekday, separators and grouping, currency, paper, units;
  - the preview, built from them: strftime with glibc's flags, numbers,
    money, "A4" or "Letter", "Metric" or "US", "Weeks start on".
- **`zones.rs`:** tzdata's `zone.tab` with `iso3166.tab`'s names.
  - One line per country and zone, so Sweden finds Stockholm.
    `zone1970.tab` would give Berlin.
  - glibc's country names are added for the search, and shown where tzdata
    shortens one ("Britain (UK)" → "United Kingdom").
  - Offsets in words ("UTC+5:30"), and zone names checked.
- **`computer.rs`:** `computer.json`, schema 1:
  - `automatic-time-zone`, `language`, `formats`, `name`, each optional;
  - checked, and its changes in words ("Language: German (Germany)");
  - `needs_login` (true when the language or formats changed);
  - the name's rules, a name suggested from words ("Kyle's Laptop" →
    `kyles-laptop`), and the clock's state in words.
  - `computer.json` joins H1's files.

### gimbald: `SetComputer(s json)`

- Polkit `io.github.kcanady21.gimbal.computer` (an administrator, kept a
  few minutes).
- Each locale is checked against glibc's sources (`GIMBALD_I18N`, set by
  the module).
- Writes `computer.json` and rebuilds. A failed rebuild puts the old file
  back, and the same file again is "Nothing to change.". History records
  the words.

### gm-system: `timedate.rs`

- timedated: the zone, whether the clock is set from the internet and
  synced, and `SetTimezone` with polkit's interactive prompt.
- systemd: whether automatic-timezoned is enabled.
- logind `Reboot`.
- Noctalia's clock settings: `settings-open-widget main clock`, after
  `settings-close`, as M9 found.

### Gimbal Manager: `time_page.rs`

- **Settings → Time & language**, after Users, and `--time`.
- **Time:**
  - today in the formats in use;
  - **Set the time zone automatically**;
  - **Time zone**: a searchable list, Enter picks the first match. It
    changes at once and is greyed out while automatic is on;
  - **Clock**: "Set from the internet", or "· not synced yet".
- **Language & formats:**
  - **Language** and **Formats**: searchable lists, formats by country;
  - **Restart now**, shown after a change, with a question first.
- **How the formats look:** date, time, numbers, money, paper, units, the
  first day of the week; and a button to the top bar's clock in Noctalia's
  settings.
- **This computer:** the name, made into one the system takes.
- The package's wrapper sets `GIMBAL_I18N` (glibc's `share/i18n`) and
  `GIMBAL_ZONEINFO` (tzdata).

### gimbal-nix

- **`computer.nix`** (new, in desktopModules), reading `computer.json`
  (`computerFile` for installed systems; none for the VM and the ISO). It
  sets each of these with `mkOverride 90` over the installer's lines:
  - `services.automatic-timezoned.enable`;
  - `i18n.defaultLocale`, and `i18n.extraLocaleSettings` for the eight
    format categories;
  - `networking.hostName`.

  An activation script sets the kernel's name to `networking.hostName`. A
  switch alone left it old (step 0).
- **`timezone.nix`:** every profile now has `time.timeZone = null`, with
  `/etc/localtime` seeded from `gimbal.timeZone` when it's missing. This
  was laptop.nix L6's; it moved here and applies to desktops too. Laptops
  keep automatic-timezoned on by default.

## Different from the brief, or found while building

- **No isocodes.** glibc's own locale sources carry the names in English and
  in each language, and tzdata has `iso3166.tab`, so the lists need no new
  package.
- **Restart, not log out (LT1).** After logging out and in, the session had
  the new `LANG` but no format variables. Kyle's lingering systemd user
  manager reads `/etc/locale.conf` only when it starts, and it gives Mango
  its environment. gimbal-session adds `LANG` but not the `LC_` variables.
  - **After a restart**, the user manager, Mango and the apps all had both
    (`vm-4-language.log`).
  - So the page offers **Restart now** (logind), and the words say "after
    the computer restarts".
  - A fix in gimbal-session (passing `LC_*`, or updating the user manager's
    environment at login) would make logging out enough. Not done here: it's
    gimbal-session's code.
- **A new language or formats restart most system services** (NetworkManager,
  polkit, journald, sshd…). The rebuild changes glibc's locale archive,
  which every unit's environment names (step 0). The progress dialog says
  the network may drop for a moment. A name alone restarts only Avahi.
- **Automatic time zone needs Wi-Fi.** On the VM's wired network, geoclue
  disabled its IP source ("Unknown IP source method '(null)'") and
  automatic-timezoned waited forever. The switch now says "without Wi-Fi
  the zone stays as it is". Turning on geoclue's IP lookup for wired
  desktops would be a separate decision (it sends the address to a
  location service).
- **The zone change asks for a password** through timedated's own polkit
  action (`auth_admin_keep`), as UA6 wants.
- **Found in the VM, fixed:**
  - the "Language & formats" heading didn't show (group titles are markup;
    `&` needed escaping);
  - the date and time row was dim;
  - the name field went back to the old name while the change was waiting
    for the password (the page's refresh). A pending name is kept now, with
    a UI test.

## Checks

- **[observed] `scripts/check.sh` passes** (`m12-logs/check.log`).
  - **gm-core: 216.** The locale sources (escapes, copies), the list and
    names, previews for en_US, en_GB, de_DE, fr_CA and hi_IN, grouping,
    zones by city, country and other names, offsets, `computer.json` both
    ways, changes in words, names, the clock in words.
  - **gimbald: 47.** SetComputer writes, rebuilds and records; "Nothing to
    change."; refusals (not JSON, a bad name, a locale glibc doesn't have,
    a locale in the wrong form); a failed rebuild puts it back; going back
    brings the old file.
  - **UI: 135**, 3 new:
    - the zone (searched by country, glibc's name and city; picked;
      automatic on and off);
    - language and formats (the preview before and after, Restart, Noctalia's
      clock, a failure);
    - the name (suggested, kept while pending, an empty one refused).

    The AI-off walk passes with the page in it.
- **[observed] Step 0** (`step0-vm.log`, `step0b-vm.log`, `step0c-vm.log`,
  `step0-laptop.log`): as in the brief, plus:
  - formats and a name changed by a rebuild cost about 30 s, building only
    the needed locales;
  - logins get the values through PAM's environment;
  - Avahi announces the new name, but the kernel's name stays old;
  - formats restart most services, a name only Avahi;
  - Noctalia's clock opens with `settings-open-widget main clock`.
- **[observed] The build VM**, installed-style, with a VM test password
  (kyle's hash and keyrings backed up first):
  1. **An old-style desktop** (`vm-0-old-desktop.log`): with a NixOS-managed
     zone (Europe/Berlin), timedated refused ("Read-only file system").
     After switching to this tree, the link was the seeded America/New_York
     and changeable.
  2. **The page** (`screens/m12-2-page.png`): automatic on (the VM's laptop
     profile), the zone greyed out, the clock synced, the preview.
  3. **Automatic off** (`vm-2-zone.log`): the users-style polkit prompt with
     this action's words, a rebuild, the service gone, the zone row active.
  4. **The zone:** searched "paris", Enter, timedated's polkit prompt. The
     link, `date`, the top bar's clock and the page changed at once. Paris
     stayed through six later rebuilds to new generations and two restarts.
  5. **Formats → United Kingdom** (`vm-3-formats.log`): searched "kingdom"
     (five rows, British English first). `/etc/locale.conf` had the eight
     `LC_` lines, en_GB built, no failed units, the preview British and
     24-hour, Restart now shown.
  6. **Language → German** (`vm-4-language.log`): searched "deutschland".
     - After a logout and login only `LANG` reached Mango (above).
     - After a restart, the user manager and Mango had both.
     - Calculator, started from the launcher, had German menus and a "."
       decimal point (British formats);
     - the greeter and Noctalia's settings followed too.
  7. **The name** (`vm-5-name.log`): "Den PC 2" → `den-pc-2`. The kernel's
     name, `/etc/hostname` and Avahi's `den-pc-2.local` changed at once.
  8. **Language back to American English, then Restart now**
     (`vm-6-restart.log`): asked first, then restarted. Afterwards the user
     manager had `LANG=en_US.UTF-8` with British formats, and the name and
     Paris were kept.
  9. **Noctalia's clock button** opened its clock widget's settings
     (`screens/m12-21-noctalia-clock.png`).
  10. **Automatic on a wired network** (`vm-7-geoclue.log`): no location,
      as above.
  - Afterwards: kyle's original hash (checked equal) and keyrings back;
    `computer.json`, the test mouse and its pointer rule removed; the zone
    back to America/New_York; the VM back on gimbal-nix `bb22fa6` (0.20.0)
    and powered off (`restore.log`, `deploy-normal.log`).
- **Not checked:**
  - Automatic time zone finding a location (no Wi-Fi in the VM); on the
    laptop it already works.
  - Bluetooth's name after a rename (no adapter in the VM). BlueZ reads the
    name from hostnamed when it starts, so it may keep the old one until a
    restart.
  - The final wording change on the automatic switch ("without Wi-Fi…") was
    made after the VM run (the tests cover the page).

## Real hardware (Kyle, on the laptop)

1. Automatic time zone: it should still be right. Turn it off, pick another
   zone, then turn it on again.
2. Formats you'd like (e.g. United Kingdom for day-month dates), then
   **Restart now**. Check dates in Gimbal Files and Calculator.
3. Optional: rename the laptop. After a restart, check how your phone sees it
   over Bluetooth.
