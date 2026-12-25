# Gimbal Manager: rules for agents

Gimbal Manager is Gimbal OS's settings app and app manager in one: Rust, GTK4 +
libadwaita, for Wayland. The plan is `../gimbal-manager-prompts/SCOPE.md`; the
system design it fits into is `../gimbal-nix-prompts/GIMBAL-OS-ARCHITECTURE.md`.
Kyle owns it and approves every change.

## Layout

```
crates/gm-core      settings logic: Wi-Fi lists, eduroam form -> NM settings, displays (screens,
                    snapping, monitors.conf rules, M2), failure messages,
                    apps.json (schema 1), .deb control parsing, install commands (command,
                    sandbox reports, homeapps = commands.json, translate = recorded lines
                    -> recipes, choices = the user's saved choices for lines, P6c3c, assistant = the AI request and answer; agents = D16's
                    registry and settings; ownupdate = the dpkg and pkexec lines an
                    app's own updater runs, M54; deb_update + debver = .deb
                    update checks, P5d; sysupdate = flake.lock, the kernel guard, the prepare's
                    record and the weekly notification's rules, P5e; the update's size from the dry
                    run and the free space it needs, M37; generations = earlier systems,
                    their records, "previous" and the boot-menu check, H1; drives = drives.json, mount
                    options, crypttab lines, folder rules, system partitions, M3; sound = the sound system's
                    state in plain words, volumes, balance, modes, M4; bluetooth = BlueZ's state in
                    plain words, the order, types, services, pairing questions, M5; keyboard = the
                    layout list, keyboard.conf both ways, keyboard.json, M6; shortcuts = Mango's
                    bindings in words, the catalog, shortcuts.json over the defaults, M6b; accents =
                    the hold-for-accents table, state machine and off rules, M7; pointer =
                    pointer.conf both ways, each mouse's device rule, Mango's device list, M8;
                    shortcuts also keeps mouse, scroll and swipe changes, M8 MT4; power = power.json,
                    the battery, modes and Noctalia's idle timers in words, M9; vpn = VPN kinds,
                    WireGuard files, the IPsec/OpenConnect forms and their NM settings; ipconfig =
                    details and IPv4 settings; tailscale = its status and exit nodes, M10; exit_nodes =
                    regions, which servers to time, the fastest, the nearest-city fallback, the
                    command's JSON, Noctalia's bar lists, M35; users =
                    users.json, usernames, password strength, fingerprints and passwd in words, M11;
                    computer = computer.json, the name's rules, the clock in words; locales = glibc's
                    locale sources: the list, names, formats and the preview; zones = tzdata's
                    zone.tab searched, offsets in words, M12; printers = CUPS's answers
                    (ipptool CSV, lpoptions) in words: states, reasons, ink, jobs, choices,
                    addresses and queue names, M13; defaults = the kinds of file and
                    their types, mimeapps.list as text, which apps a kind offers and what its
                    row says, M14; about = DMI, cpuinfo, meminfo, lspci and drives in words,
                    Copy details; firmware = fwupd's devices, releases and remotes as plain
                    data, flags, notes, where a file comes from, errors in words, M15;
                    storage = the drive's parts, which earlier systems go, gc lines, caches by
                    name, snapshot findings, Flatpak's unused runtimes, M16; accessibility =
                    the text and pointer sizes, accessibility.conf both ways, what the page
                    shows from GTK's settings and the file, M17; privacy = Flatpak permissions as
                    switches, overrides and store entries, the Trash cleanup's tmpfiles rules,
                    history ages, M18; startup = autostart entries over the system's, Gimbal's
                    own left out, Mango's OnlyShowIn/NotShowIn, overrides, unit names and the
                    delay drop-in, M19; appearance = font names, button-layout both ways,
                    appearance.conf, the X11 pointer file, Xcursor previews, pointer theme and
                    Noctalia's answers in words, M20; and the window look (borders, gaps
                    with their modes, see-through, the default layout and Mango's layouts
                    in words) in the same file, M22; background = Mango's clients as the
                    Background portal's app states, the "running in the background"
                    question and its answers, portal-written autostart files, M23; export = an
                    export's form (manifest, choice files, pieces, sums), what's always left
                    out; restore = staging, another Linux's clashing settings, bundled apps'
                    profile moves, apps.json and drives.json merges, pending and the report,
                    M24; theming = theming.json and the person's global Flatpak override's
                    two read-only GTK entries, M25; firewall = firewall.json (openings on
                    every network or home networks only, the checks), presets, typed ports,
                    Gimbal's own openings from firewall-open.json in words, M26; bootmenu =
                    limine.conf's earlier systems renamed (titles, comments, heading only)
                    from the profile and gimbald's records, ASCII plus ·, M27; graphics =
                    cards and readings in words, drivers, vainfo codecs, Mango's drawing
                    card from fdinfo, graphics.json (the desktop's card), the switch
                    popup's words (never "restart"), gaming.json, M28;
                    starter_apps = the welcome's 57 apps, one source each (D13), the
                    install plan, M29; ways to install a command app (Hermes: Desktop app
                    or Terminal only), M36; welcome = welcome.json, the changelog for What's
                    new, the tour's keys, M29; aptbridge = the apt bridge's
                    stand-ins (apt-get, dpkg, dpkg-query, pkexec): their argument
                    forms, dpkg-query's answers from apps.json, who may remove what,
                    History's words, M30;
                    sharing = sharing.json, authorized_keys
                    lines, net usershare info, Sunshine's answers and PINs, M21;
                    settings_search = Settings' pages and the settings on them by the
                    titles the pages show, with other words, ranked (Dec 9); terminal =
                    `gimbal install|remove|search|list|try` as data: the arguments, finding
                    NAME in the Store's index (recipe id, attribute, Flatpak id, name, the
                    welcome's own apps, then mainProgram), the app page's D13 choice, the
                    lines and JSON, `nix shell` for try, M39; auto_update = M40's
                    "Update automatically": auto-update.json's choices over the defaults
                    table (on, Maya off), D2's one-time Maya carry-over, the week's record,
                    the notification's line, staged .deb/AppImage updates and the merge
                    the prepare and Update now share; place = AI-D12's drive-then-folder
                    rules (drives from lsblk with their UUIDs, each engine's needs, the
                    folder per drive, `Models`, the subvolume rule), maya_setup = Maya's
                    use of them; local_ai = the engines' installs by D13, llama.cpp's
                    package per card, vLLM's cards, AI2/AI3); versions = M41's "Most
                    up to date" or "Stable": settings.json's default, apps.json's
                    `channel`, both versions from the index and package list, Nix's
                    version order, the app page's offer, the Library's card and
                    notes, apps-held.json and blaming a failed build on a latest app;
                    mango = which Mango socket `mmsg` should use: the variable, else the
                    compositor at the other end of the Wayland socket (SO_PEERCRED), never
                    a newer test copy (M43; gimbal-accents, gm-system, gimbal-portal and
                    `gimbal-client mango-socket` use it);
                    screen = M50's screener: the label (Warning signs, Not yet known, Known
                    publisher) from fixed checks, the assistant only ever stricter; setuid = the
                    files a .deb makes setuid, Electron's sandbox helper told apart by
                    data/electron-sandbox.json (its notes never change the label); maint =
                    maintainer scripts read as shell, never run; netrec =
                    what a run connected to, from pasta's capture and strace; protected = the
                    places malware is after; project_folder = a project cloned by hand
                    (gm-system's netrec, trial, screened, project_folder run them; gm-ui's
                    screen_ui.rs shows them); rooms = M51's rooms: modes, rooms.json, what's
                    hidden and caught, the words; lockers = command apps in a folder of their
                    own: launchers, the tools they bring and their NixOS packages.
                    No GTK, no D-Bus.
crates/gimbal-ai    Local AI's library, the start of the director (SCOPE-AI.md AI-D11): no
                    GTK, no glib. Finding models (scan.rs: GGUF headers through gguf.rs,
                    split sets, projectors, safetensors folders, the Hugging Face cache,
                    one row per file by device + inode), the engines (engines/: Project
                    Maya through gimbal-maya models|delete-plan|delete, Strata, Ollama's
                    API, llama.cpp, LM Studio's lms, vLLM; one trait, a command runner and
                    HTTP fetch as parameters, sys.rs's Recorded for tests), removal
                    (remove.rs: the plan, checks, delete, log), ~/.config/gimbal-ai/
                    settings.json, ~/.local/state/gimbal-ai/catalog.json (disconnected
                    drives); finder.rs puts it together. examples/gimbal-ai-scan: a
                    read-only scan of this computer. AI4: the director (`gimbal-ai serve`,
                    src/main.rs; director/ behind the `director` feature, tokio + hyper:
                    the swap queue, http.rs on 127.0.0.1:13300, control.rs the socket),
                    protocol.rs + client.rs (Gimbal Manager's blocking client), names.rs
                    (stable names), memory.rs (the check, the display card, ROCm's order),
                    rewrite.rs (only the model's bytes change), log.rs, settings schema 2
                    under an flock; the adapters load/unload/loaded/idle. Its contract is
                    docs/director.md; Gimbal Manager uses it without the `director`
                    feature. AI4b: calibration.rs (Quick's sizes and halfway steps,
                    llama.cpp's log lines, Ollama's /api/ps, Maya's estimate, the filler
                    text, the fill's stoppable request, calibration.json and "old");
                    director/calibrate.rs (calibration as the queue's lowest entry: the
                    quiet minute, giving way to requests, the reserve read every second,
                    Quick, Thorough, Maya's size put back); the adapters' test_load,
                    abort_load, tokenize_url, set_context (Ollama's own num_ctx, T6).
                    AI8d: assistant.rs (assistant.json, the file guard: never-readable
                    and never-writable lists, the read and write gates, the diff);
                    director/assistant.rs (assistant.ask/run jobs, the tool loop for
                    API providers and Local AI, Claude Code and OpenCode with only
                    /mcp/gimbal, tokens, approvals); director/files.rs (the five
                    file tools, undo, the file log); assistant_tests.rs.
                    AI6 + AI7: recommend.rs (data/recommendations.json, the tier
                    table with each pick's repo, commit and files; reading the
                    computer; choosing the tier; fit words); hf.rs (pasted links,
                    a repo's file list as rows); director/download.rs (recommend,
                    hf.repo, the hf download jobs, downloads.json, the stall retry
                    without Xet); download_tests.rs. AI7b: director/maya_job.rs
                    (models.download.maya: Maya's own setup as a download job in
                    a transient unit of its own, gimbal-ai-setup-maya-<job>, its
                    log followed, Pause/Resume/Stop, survives director restarts).
                    AI9: speech.rs (Kokoro's voices from the model's metadata,
                    whisper-server's and sherpa-onnx's arguments, the card
                    Whisper runs on, OpenAI's speech fields, WAV and PCM);
                    director/speech.rs (/v1/audio/transcriptions through
                    whisper-server in gimbal-ai-speech-to-text, started on
                    the first request and stopped when idle; /v1/audio/speech
                    through one sherpa-onnx run per request; a Host trait for
                    tests); speech_tests.rs.
crates/gm-network   NetworkManager over D-Bus (GIO), a fake for tests, examples/gm-wifi (a terminal driver);
                    net.rs: wired ports, VPNs, details, IP settings, add/switch/delete, OpenVPN
                    import through nmcli, a watch (M10); zones.rs: saved networks'
                    connection.zone (home networks, set as the user and reapplied, M26)
crates/gm-system    the client of gimbald (GIO), examples/gm-apps (a terminal driver), displays.rs
                    (Mango's wlr-output-management, saving monitors.conf, mirroring; M2,
                    examples/gm-displays), and
                    src/bin/gimbal-client (`gimbal update|apply|back|good`, the nightly prepare, P5e;
                    `boot-names`, run by gimbal-nix's Limine hook after every bootloader
                    install, M27); sandbox.rs runs
                    install commands in bubblewrap as the user, under a terminal of their own so
                    their questions are answered in the run dialog, with `| sudo bash` scripts run
                    as a fake root that records (P6d; examples/gm-sandbox); the log keeps the
                    questions, and a stopped run's programs and last commands (M36);
                    assistant.rs: keyring, nixpkgs lookup, the request (examples/gm-assistant);
                    udisks.rs: the drives udisks2 sees, unmount/lock/unlock as the user
                    (M3, examples/gm-drives); sound.rs: the PulseAudio API on PipeWire's
                    PulseAudio server through libpulse on glib's main loop, pw-play for Test…,
                    pw-record for the level meter (M4, examples/gm-sound); bluetooth.rs:
                    BlueZ over D-Bus through GIO, and the pairing agent, registered only while
                    a dialog needs it (M5, D17; examples/gm-bluetooth); keyboard.rs: Mango's
                    layout in use (mmsg watch), keyboard.conf written whole (M6), --apply-shortcuts
                    (M6b), the accents daemon's status and open apps (M7); pointer.rs: Mango's
                    device list (mmsg get all-devices) and pointer.conf written whole (M8); power.rs:
                    power-profiles-daemon, UPower (charge limit), logind, Noctalia's idle values (M9);
                    tailscale.rs: the `tailscale` command as its operator (M10); exit_nodes.rs: a
                    country's fastest server (ping, netmap, suggest, the cache) and Gimbal's
                    tile on Noctalia's bar through `noctalia msg` only (M35); users.rs: the
                    accounts, your picture (AccountsService), your password (`passwd` in a pty
                    through `script`), fingerprints (fprintd) (M11); timedate.rs: timedated's zone and
                    clock, automatic-timezoned's state, restarting, Noctalia's clock settings (M12);
                    printers.rs: CUPS read with ipptool, lpoptions, lp, cancel, ippfind, and
                    cups-pk-helper over D-Bus for adding, removing, pausing (M13); defaults.rs:
                    GIO's apps and defaults, the person's choices set and reset through GIO,
                    mango-mimeapps.list kept from winning over them (M14); about.rs: what
                    Settings → About reads (M15); firmware.rs: fwupd over D-Bus (GIO): devices,
                    Check now (UpdateMetadata), Install with a file descriptor and progress (M15);
                    storage.rs: du under nice/ionice, the GC dry run, caches and CACHEDIR.TAG
                    folders, clearing, the Trash, big downloads, Flatpak's unused runtimes (M16);
                    accessibility.rs: GTK's accessibility settings through GSettings and
                    ~/.config/mango/accessibility.conf (M17); privacy.rs: flatpak info/override
                    --user, the portal permission store, GNOME's privacy keys, recently-used.xbel,
                    ~/.config/user-tmpfiles.d (M18); startup.rs: the autostart folders, the
                    person's files and delay drop-ins, systemctl --user daemon-reload and
                    is-active, GIO's apps for Add (M19); appearance.rs: fonts, the pointer and
                    button-layout through GSettings, ~/.config/mango/appearance.conf,
                    environment.d, pointer themes, the person's fonts and fc-cache, Noctalia's
                    style read with `noctalia msg` (M20); sharing.rs: what's running, the
                    addresses, authorized_keys written private, net usershare, Sunshine's
                    credentials (keyring, its own salted hash) and API through curl's
                    standard input (M21); export.rs: the home folder's walk, tar | zstd |
                    age (its library) | pieces with SHA-256, the export run; restore.rs:
                    finding exports and other drives' home folders (udisks mounts them
                    read-only), staging, the restart's swap (`gimbal-client
                    finish-restore`), Put back (M24); graphics.rs: /sys/class/drm cards and
                    hwmon, lspci -mm -D, vainfo, the Mesa version, Mango's fdinfo,
                    graphics.json, `gimbal-session switch-card` (M28); aptbridge.rs and
                    src/bin/gimbal-apt-bridge (M30: `run APP -- PROGRAM` starts a bridged
                    app in a bubblewrap view with Ubuntu's os-release, the stand-ins and
                    copies of its own programs in /usr/bin; `stand-in NAME` answers them;
                    installs go to InstallMany marked with the app); terminal.rs: M39's
                    `gimbal install|remove|search|list|try` run against the index files,
                    apps.json, Flatpak, gimbald and `nix shell` (Env, Io; gimbald's
                    session test drives it); theming.rs: theming.json and
                    ~/.local/share/flatpak/overrides/global, `--apply-theming` (M25);
                    auto_update.rs: auto-update.json and the week's record, written whole
                    (M40); versions.rs: settings.json (M41's default) and the held
                    file; room.rs and src/bin/gimbal-room (M51: `run APP -- PROGRAM`: the
                    bubblewrap view, the filtered bus, the scope, notices, the log, caught
                    files; `fix-entries`, M54); ownupdate.rs (M54: an app's own Update
                    button, handed to Gimbal Manager's preview); opened.rs (a private copy of
                    a file someone opened to install, made before it's read: the preview, the
                    trial and gimbald all get it); local_ai.rs: the cards' ROCm targets (kfd), the home folder's
                    snapshots, a models folder by the subvolume rule, Strata's data_dir
                    (AI2)
crates/gimbald      the root service: InstallDeb/InstallNixpkgs/InstallRecipe/InstallTranslated/Remove/Apply over
                    D-Bus, polkit, jobs, rollback; Update and Prepare (update.rs, P5e: Gimbal OS
                    updates, the kernel guard, the nightly prepare that steps aside for any other
                    call; M37: both check free space against the update's size first); exits when idle or retired (Retire, root only) so a
                    new gimbald takes over after an update (P1b);
                    keyboard.rs (M6: SetKeyboard checks the layout list, keyboard.json, a rebuild);
                    power.rs (M9: SetPower checks power.json, a rebuild);
                    users.rs (M11: SetUsers checks users.json, a rebuild, passwords on an fd
                    to chpasswd, chage, deleting a removed person's home);
                    computer.rs (M12: SetComputer checks computer.json and its locales against
                    glibc's, a rebuild);
                    restore.rs (M24: RestoreChoices takes an export's choice files and
                    imported apps' files as fds, checks and merges them, one rebuild);
                    firewall.rs (M26: SetFirewall checks firewall.json, a rebuild, undo);
                    gaming.rs (M28: SetGaming checks gaming.json, a rebuild, undo);
                    many.rs (M29: InstallMany: packages, recipes, .debs and AppImages
                    in one rebuild, one at a time after a failure; M30: `updated_by` for
                    the apt bridge, only apps on gimbal-nix's bridge list);
                    staged.rs (M40 Part C: StageUpdates takes the weekly run's .deb and
                    AppImage downloads as fds, only newer versions of installed apps, into
                    the store with `staged-ID` roots and prepared/staged.json; the prepare
                    builds a copy of the config with them in and leaves out what doesn't
                    build; Update now installs what was prepared; polkit stage-updates,
                    no password for wheel by the module's rule);
                    held.rs (M41: SetChannels, and holding back a most-up-to-date
                    app that doesn't build in Update now and the prepare, in
                    apps-held.json beside apps.json);
                    watch.rs (M51: `gimbald watch`, gimbal-watcher.service: fanotify marks
                    on a room's own mounts); rooms.rs (SetRooms, no rebuild);
                    sharing.rs (M21: SetSharing writes sharing.json and rebuilds;
                    SetSharingPassword sets the caller's Samba password with smbpasswd,
                    the password on an fd);
                    cleanup.rs (M16: RemoveSystems keeps the newest N plus the ones in use,
                    booted and marked, rewrites the boot menu, collects garbage; CollectGarbage;
                    FreeSnapshots runs gimbal-snapshots free --yes);
                    history.rs (H1: a record of each generation, then the boot menu's names
                    again (M27), GoBack, D2's history in a bare
                    repo outside /etc/nixos, SetHistory/DeleteHistory); known_good.rs (M55:
                    SetKnownGood marks a system or takes the mark off, no rebuild: a profile of
                    its own, `system-profiles/known-good-N`, and its own copies of the record
                    and the imports' roots); drives.rs (M3: AddDrive
                    tries the drive first, then drives.json and a rebuild; RemoveDrive);
                    tests/ run it on a private dbus-daemon with fake nix-store, nixos-rebuild,
                    nix-env and system profile
crates/gm-ui        the app (binary gimbal-manager): app_icons.rs (installed apps' icons from
                    their .desktop files, 0.39.2); window.rs (tabs Settings, Store, Library, AI;
                    Settings sidebar and its search: results in the sidebar's place,
                    a setting opened, scrolled to and marked; Ctrl+F; a setting this
                    computer hides isn't offered), wifi_page.rs, apps_page.rs (the Store's and the Library's
                    lists, jobs, progress), apps_watch.rs (M46: apps.json, apps-held.json and
                    apps-pinned.json changed elsewhere, e.g. `gimbal install`, read again once
                    gimbald's job has finished; gm-system's `Client::watch_jobs`), library_page.rs (the Library's Gimbal OS group, P5e),
                    sandbox_ui.rs (the sandbox run, review and home-folder lists),
                    displays_page.rs (Settings → Displays, M2; `--displays`),
                    history_page.rs (Settings → History, H1: going back, the history, the
                    boot-menu case, the stars that mark a system as known good (M55);
                    `--history`, `--check-boot`), known_good.rs (M55: "Update Gimbal OS?" with
                    the mark, asked by both update buttons), drives_page.rs (Settings →
                    Drives, M3; `--drives`), sound_page.rs (Settings → Sound, M4; `--sound`),
                    bluetooth_page.rs (Settings → Bluetooth, M5; `--bluetooth`),
                    keyboard_page.rs (Settings → Keyboard, M6; `--keyboard`; its Accents section,
                    M7), shortcuts_page.rs (Keyboard shortcuts, M6b; `--shortcuts`, Super+/;
                    `--apply-shortcuts` with no window; mouse buttons and the scroll wheel are
                    captured there too, M8), pointer_page.rs (Settings → Mouse & touchpad, M8;
                    `--mouse`: the touchpad, its swipes, the mouse, each mouse, middle-click
                    paste, Try it), power_page.rs (Settings → Power, M9; `--power`),
                    network_page.rs (Settings → Network, M10; `--network`: connections and IP
                    settings, VPNs, Tailscale's exit nodes by region, Show on the top bar;
                    `--exit-nodes`), exit_node_cmd.rs (`--exit-node status|list|fastest|off|set`,
                    the bar tile's JSON, no window, M35), main.rs's `--apps` (M39: gimbal-nix's
                    `gimbal install|remove|search|list|try`, no window; `--install-command TEXT`
                    and `--welcome-app ID` are what it hands to the window),
                    users_page.rs (Settings → Users, M11; `--users`: you, fingerprints, other
                    people), time_page.rs (Settings → Time & language, M12; `--time`: the zone,
                    automatic or picked, language and formats with a preview, the name),
                    printers_page.rs (Settings → Printers, M13; `--printers`: printers, a
                    printer's dialog, adding one), defaults_page.rs (Settings → Default apps,
                    M14; `--default-apps`: a drop-down per kind, Other file types…, Back to
                    Gimbal's choices), about_page.rs (Settings → About, M15; `--about`: this
                    computer, software, Copy details, firmware through fwupd), storage_page.rs
                    (Settings → Storage, M16; `--storage`: the drive's parts, earlier systems,
                    unused files, caches, Trash, downloads, snapshots, Flatpak),
                    accessibility_page.rs (Settings → Accessibility, M17; `--accessibility`: text
                    size, high contrast, pointer size, shake to find (Mango's cursor_shake),
                    reduce animation), privacy_page.rs (Settings → Privacy, M18; `--privacy`:
                    sandboxed apps' permissions, history, the Trash cleanup, location),
                    startup_page.rs (Settings → Startup apps, M19; `--startup`: the apps that
                    start at login, switches, Start later, Add an app…, Remove),
                    appearance_page.rs (Settings → Appearance, M20; `--appearance`, and `--windows` scrolled to its Windows group for the bar's Gimbal Layouts tile, Handoff 14: Noctalia's
                    style read only, the Flatpak apps switch (M25), fonts, your fonts, pointer style, title-bar buttons;
                    its Windows group is windows_group.rs, M22: a live preview, sliders,
                    gap modes, see-through switches, layout pictures),
                    export_page.rs (Settings → Export & restore, M24; `--export`: Export…,
                    Restore…, a restore waiting for the restart, the report and Put back),
                    graphics_page.rs (Settings → Graphics & gaming, M28; `--graphics`: the
                    desktop's card with Switch cards and its popup, cards with live
                    readings, gaming switches),
                    firewall_page.rs (Settings → Firewall, M26; `--firewall`: this network,
                    Gimbal's openings, your openings and "Open a port…", home networks),
                    welcome.rs (the welcome, M29; `--welcome`, `--welcome-at-login`: the
                    walk-through, home page, starter apps installed together, the tour,
                    What's new; About has What's new and Welcome & tour…; `--store`),
                    sharing_page.rs (Settings → Sharing, M21; `--sharing`: this computer,
                    remote login and your keys, shared folders, remote desktop and pairing),
                    ai_tab.rs (the AI tab, AI1: `--ai`, `app.ai`; its sidebar, Assistant,
                    Local AI and Tools, AI2 + AI8; Ask first, AI8d), ask_page.rs (AI8d: the
                    Ask page, step lines, the change card, Stop, New question, and the
                    fixed jobs' run through the director), agents_page.rs (AI & Agents,
                    the AI tab's Assistant section, D16; AI8d: Local AI's model, the
                    assistant's tools, Files and its log with Undo; AI8e: each provider's own
                    model, Connect and the model list), local_ai_page.rs (Local AI: Models, Engines,
                    Remove, AI2 + AI3; AI8e: Remove… for engines Gimbal installed, Maya's
                    folder parts and its files no model uses), ai_tools.rs (AI8: the Tools section: local tools,
                    online keys, defaults, Advanced's local-pages switch, found servers,
                    each app's tools and How to add it), local_ai_director.rs (AI4: the
                    status group, Load now, Set as default, Context size, the switches,
                    Advanced, the memory dialog, the unit and its marker, events on a
                    thread; AI8: the director runs for a tool too), local_ai_install.rs (AI6 + AI7: Recommended for this computer,
                    Install a model… and its dialog, Downloads, the Maya route),
                    local_ai_speech.rs (AI9: Local AI → Speech, two switches,
                    the Turn on dialog, Install, Test),
                    local_ai_calib.rs (AI4b:
                    Find the largest size that fits…, its dialog, progress, Stop, the
                    result and Use this size), place_ui.rs (AI-D12's drive-then-folder question; Maya's
                    and Strata's), app_page.rs (one page per app
                    and browsing, P5c; its rules are gm-core's page.rs), weekly.rs
                    (`gimbal-manager --check-updates`, P5d's weekly run, and `--notify-updates`,
                    P5e's Saturday notification; no window; M40: the window updates Flatpaks
                    and Maya switched on and hands .debs/AppImages to gimbald), the
                    app page's "Update automatically" (M40), versions_ui.rs (M41: the
                    Library's "When you install an app", the card, held notices; the
                    app page's version rows are in app_page.rs), room_ui.rs (M51: an app's
                    room, `--room APP`, Library marks, Privacy's Rooms group). `--library` opens the Library tab.
crates/gimbal-portal  the Background portal's backend (M23): a session-bus service started by
                    D-Bus (org.freedesktop.impl.portal.desktop.gimbal-manager): GetAppState from
                    mmsg's client list, RunningApplicationsChanged, NotifyBackground as a
                    notification with Let it run / Stop it; no GTK; tests on a private bus
crates/gimbal-accents  hold a key for accents (M7): a Wayland input method (input-method-v2,
                    virtual-keyboard-v1, xkbcommon), the popup drawn with cairo and Pango; a
                    user service from gimbal-nix; no GTK
nix/                gimbald's NixOS module (with gimbal-restore-<user>, M24) and its NixOS VM
                    test (checks.gimbald), known-good-test.nix (checks.known-good, M55: the real
                    boot loader and cleanup), rooms-test.nix (checks.rooms, M51), the
                    xdg-dbus-proxy patch; gimbal-ai.nix, the director's user unit (AI4); both
                    in nixosModules.default
packaging/          the .desktop file; gimbald's D-Bus policy, activation file and polkit actions;
                    portal/: gimbal-portal's portal file and D-Bus service (M23)
scripts/            check.sh, headless.sh, check-starter-apps.sh (the welcome's sources: NixOS
                    apps and recipes evaluated through gimbal-nix's checks/apps.sh, Flathub,
                    .deb sources, install commands; run before a release that changes them),
                    electron-sandbox-hashes.py (the table of Electron's chrome-sandbox files;
                    run now and then for new releases)
tests/fixtures/     the Mango config for headless.sh
tests/assistant-bench/   the assistant providers' scored test (P6c3)
tests/install-scripts/   real install scripts run in the build VM's sandbox, with expected
                    results and the library file-name check (P6c4; run.sh, README.md)
```

- `gm-core`, `gm-network`, `gm-system` and `gimbald` have
  `#![forbid(unsafe_code)]` and never depend on GTK (`deny.toml` enforces
  this).

## Paths and toolchain

```
PROJ="/home/kyle/Documents/03.) Code-Projects/gimbal-manager"
T="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin"
```

Quote every path. Run cargo with `PATH="$T:$PATH"`.

## Done means

`scripts/check.sh` passes: fmt, clippy `-D warnings`, the tests on a private
display (`scripts/headless.sh`), the release build and `cargo deny check`.
Never run the UI tests on the desktop's own display: their windows take the
keyboard focus.

## Rules

- **No root.** Settings that NetworkManager owns go over D-Bus as the user
  (the `networkmanager` group). Settings that change the Nix config will go
  through gimbald later (architecture section 4); never `sudo`, never edit
  `.nix` files.
- **Secrets** (Wi-Fi and eduroam passwords) travel only inside the D-Bus call
  and stay in NetworkManager. Never on a command line, in a file, a log or the
  environment (the `gm-wifi` example's `GM_WIFI_PASSWORD` is a test-only
  exception, used only in the build VM). Clear password fields after reading.
- **Tests use gm-network's fake** (`Source::Fake`). Never point a test at the
  real NetworkManager. Real-radio checks happen in the build VM with
  `mac80211_hwsim` + `hostapd` (docs/notes/M1.md).
- **gimbald is the only root code.** Every method asks polkit first; files
  come in as file descriptors, never paths; every data change is undone
  when its rebuild fails. Its tests run it with `--test-session` on a
  private `dbus-daemon` the test starts and stops by PID (never
  `dbus-run-session`). `--test-session` is refused as root.
- **Downloaded install scripts run only in the sandbox, as the user** (P6b),
  never in gimbald and never as root. Real installers are tried only in the
  build VM (`gm-sandbox`), never on Kyle's desktop; tests use local scripts.
- **API keys for the assistant** live only in the desktop keyring and travel
  only through pipes (`secret-tool`'s and `curl`'s standard input). Tests
  use a local stand-in server; calling a real model (a paid API or a local
  model that loads into memory) needs Kyle's yes first.
- **Agent programs as the assistant** (Claude Code, OpenCode, P6c3b) always
  run with every tool off, in an empty folder of their own, with the message
  on standard input; Gimbal never stores their sign-in. **The one
  exception** (P5d, U10, Kyle Dec 5): asking where an imported `.deb`
  publishes its updates may give Claude Code its `WebSearch` and `WebFetch`
  tools and nothing else (`--restricted`, `dontAsk`, no MCP), and only after
  the user answered "Allow this time" or "Always allow" (web search Always, or Ask each time and answered;
  `AgentSettings.web`). **AI8d:** as the assistant on the Ask page (and the
  fixed jobs through the director), Claude Code and OpenCode keep every
  built-in tool off and get one MCP server, the director's `/mcp/gimbal`,
  with a per-question token in a 0600 file. Files only through Gimbal's own
  file tools there (docs/director.md, The assistant).
- **Agent settings (D16):** every agentic function must be switchable from
  the AI tab (AI & Agents) and leave no button or prompt behind when off. Off
  is a first-class choice. A new agentic function adds itself to
  `gm_core::agents::FUNCTIONS`, is built only when
  `Source::agent_allowed(id)` says so, and names its widgets `agent-…`; the
  UI test `with_ai_off_nothing_agentic_exists_anywhere` walks the window
  with AI off and fails on any `agent-` widget or shown text mentioning the
  assistant or AI outside the AI tab, the one allowed place (AI1). Settings live in `~/.config/gimbal/agents.json`. Tests use stand-in
  programs; a real Claude Code run uses Kyle's subscription and needs his
  yes. Check any new flag against the installed version before using it.
- **Certificates go to NetworkManager as data, not paths**: NixOS runs
  wpa_supplicant sandboxed and unprivileged (docs/notes/M1.md).
- **Every user-facing string is plain words.**
- Only Claude and ChatGPT run git commands; changes to git state need Kyle's
  approval; push only when Kyle says "push". No sudo.
- Every source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`.
