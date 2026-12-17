# AI5: use Local AI and the tools from other apps and devices

Brief: `gimbal-manager-prompts/AI5-other-apps-and-devices.md` (Dec 17,
2026). Built Dec 17, 2026 on `581a601` (0.63.0 notes). Everything is in
Gimbal Manager, including `nix/gimbal-ai.nix` (no change needed there:
`System.find` already looks in `/run/current-system/sw/bin`, where
Tailscale is installed, and step 0 confirmed `tailscale` works as the
user). Commits are local; Kyle pushes and tags releases.

## What was built

*(r1's Unix socket door was replaced by the loopback port 13304 in r2; see
the r2 section below.)*

- **The director (`crates/gimbal-ai`).**
  - `src/tailnet.rs`: Tailscale's `status --json` and `serve status --json`
    read into plain data, the Serve identity/words, the conflict line, and
    the API key's SHA-256 check in constant time (32-byte digest compare).
  - `src/director/tailnet.rs`: the tailnet door's runtime: the Unix
    socket `$XDG_RUNTIME_DIR/gimbal-ai/tailnet.sock` (folder `0700`,
    socket `0600`), the `tailscale serve` rule, checks, the owner's login
    in memory only, `tailnet.get`/`tailnet.set`, and start/shutdown.
  - `src/director/http.rs`: the Unix-socket door served over hyper;
    `SO_PEERCRED` (or `Config::peer_check` in tests) accepts only uid 0;
    Host and Origin checks for `NAME.TAILNET.ts.net`; owner or key auth;
    only `/v1/*`, `/api/tags`, `/api/show`, `/health` and `/mcp` served;
    `/mcp/<app>` and `/mcp/gimbal` refused; request log fields
    `via=tailnet`, `login=owner`, `key=yes`, and `refused=<reason>`.
  - `src/director/mcp.rs`: an `Access` parameter threads "tailnet" into
    every address check and the tool log line. Through the door, the
    address guard always refuses this computer and the home network, even
    when `/etc/gimbal/ai-tools.json` turns the local-pages switch on.
  - `settings.json` schema 2 gains `tailnet: {on, key_sha256}`; the
    director's `models` rows gain `projector` (a picture reader) for
    OpenCode's `attachment` and `modalities`.
  - `tailnet.set {on, key}`: checks installed, signed in, HTTPS
    certificates, CLI as user, port 443 `/` conflict; starts the socket
    and runs `tailscale serve --bg --https=443 unix:…`; turning off or AI
    going off stops the socket and runs `tailscale serve --https=443 off`
    only when 443 `/` points at our socket, then checks status again; start
    with `on` puts the rule back if missing. All problem lines are in
    plain words.
- **`gm-core` (`src/other_apps.rs`).**
  - OpenCode's block (`provider.local` with each model's context, output
    `min(65536, context/2)`, `tool_call`, projector → `attachment` and
    `modalities`; tools under `mcp.servers.gimbal`), Claude Code's and
    Hermes's command builders and command-line quoting.
  - The byte-for-byte JSON rule: a small ordered JSON parser/pretty
    printer (same two-space form, trailing newline preserved) because
    enabling serde_json's `preserve_order` workspace-wide changed key
    order in other JSON outputs and broke existing tests. It parses
    Kyle's real file shape and writes it back byte for byte (checked on a
    read-only scratch copy); comments/other formatting fall back.
  - Only `provider.local` and `mcp.servers.gimbal` added or replaced;
    removal takes only those out (and removes empty parents); Maya's own
    provider warning; out-of-date counts (added, removed, context size
    changed); hand-edit detection; `connected.json` schema 1 under
    `connected.json.lock`; key generation (32 random bytes, base64url,
    `gai-` prefix) and SHA-256 helpers.
- **`gm-system` (`src/other_apps.rs`, `assistant.rs`).**
  - Connect/Update/Disconnect for OpenCode (JSON edit), Claude Code
    (`claude mcp add/remove --scope user`), and Hermes (`hermes config
    set/unset`, `hermes mcp add/remove` with its prompts answered on
    stdin, optional `agent.disabled_toolsets` web switch). Backups
    `FILE.gimbal-YYYYMMDD-HHMMSS` next to the file before every write,
    newest 5 kept; a refusing command restores the backup (or removes a
    newly created file) and leaves the file as it was.
  - Real config folders from the apps' own variables (`CLAUDE_CONFIG_DIR`,
    `XDG_CONFIG_HOME`/`OPENCODE_CONFIG`, `HERMES_HOME`) then defaults;
    tests and the UI's fake source use scratch homes and stand-in
    programs only.
  - Tailnet API key in the desktop keyring with attributes
    `application gimbal-ai key tailnet` (tests' fake file
    `<dir>/keys/tailnet`).
- **`gm-ui` (`src/other_devices.rs`, `local_ai_director.rs`,
  `local_ai_page.rs`, `ai_tools.rs`, `ai_tab.rs`).**
  - Local AI's **Use from other apps and devices** group replaces
    Advanced's **Address for apps** row: this computer's `/v1` and `/mcp`
    with Copy; **Use from my other devices** with the exact subtitles;
    tailnet `/v1` with Copy and **Show QR code**; tailnet `/mcp`; **Also
    let others use it with a key**; key row with Copy and **New key**; the
    problem line; OpenCode, Claude Code and Hermes rows with Connect…,
    Update… (OpenCode out of date) and Disconnect…; **Other apps and
    phones**.
  - The QR dialog draws the address only with `qrcodegen 1.8.0` (MIT,
    no dependencies, draws straight into GTK's cairo surface; passes
    `cargo deny`).
  - The Connect dialog shows the file path, the exact lines in a
    monospace box, the backup note, Claude Code's Anthropic note, Maya's
    provider line, Hermes's web-tools checkbox (off by default), conflicts
    asking to replace with Cancel default, and the fallback with **Copy**
    and **Close** and nothing written.
  - Update shows the change line, and when hand-edited shows the current
    entry and what Gimbal will write and asks first (default Cancel).
    Disconnect shows what will be taken out, then removes only Gimbal's
    entries.
  - Tools section's **How to add it** becomes **Connect…**, opening the
    same dialog; **Choose tools…** stays. Connect/Update/Disconnect write
    `connect app=… action=… backup=…` lines to the director log.
  - Every widget starts `agent-` (`agent-local-other-…` in Local AI,
    `agent-connect-…` dialogs); with AI off nothing shows or runs.

## Step 0 findings (Dec 17, 2026)

Read-only checks only; no `tailscale serve` command that changes config was
run, and no Kyle login or tailnet name is written here or in tests/docs
(placeholders `alice@example.com` and `desktop.example.ts.net`).

1. **Tailscale 1.106.4:** `tailscale serve --help` lists Unix socket
   targets (`unix:/path`), `--bg`, `--https`, `--set-path`. `tailscale
   serve status` says `No serve config`; `serve status --json` is `{}`.
   `tailscale status --json` reports `BackendState: Running`, HTTPS
   certificates on (`CertDomains` has one entry), MagicDNS on, Self has a
   `UserID`/`DNSName`/`HostName`, no `Tags` (a user's computer, not a
   tagged device).
2. **Tailscale's identity headers:** per Tailscale's Serve and identity
   docs, Serve sets `Tailscale-User-Login`, `Tailscale-User-Name` and
   `Tailscale-User-Profile-Pic` for a user's device, strips them when a
   client sends them, and tagged devices get none. Confirming this against
   1.106.4 is the live check on port 8443, **pending Claude's review with
   Kyle's yes** (not run in this build; tests use stand-ins).
3. **The CLI as the user:** `tailscale debug prefs` shows
   `"OperatorUser": "kyle"`; the user is Tailscale's operator, so
   `tailscale serve` runs as the user without root **for a local HTTP
   port**. Correction (r2): `--help` listed Unix socket targets
   (`unix:/path`), but serving one needs root; the r2 live check got
   `sending serve config: 401 Unauthorized: must be root to serve a path
   or Unix socket`. Step 0 item 6's live test was not run (see above).
4. **The apps' commands and scratch folders:**
   - **Claude Code 2.1.337:** `claude mcp add --scope user --transport
     http NAME URL`, `claude mcp remove --scope user NAME`, `claude mcp
     get NAME` run unattended (no question, no browser). `CLAUDE_CONFIG_DIR`
     is its scratch folder: it writes `.claude.json` there (and its own
     `backups/`). `claude mcp get gimbal` showed the entry.
   - **OpenCode 2.5.0:** `opencode mcp add NAME --url URL --global` runs
     unattended and wrote **`mcp.servers.NAME`**
     (`{"mcp":{"servers":{"gimbal":{"type":"remote","url":…}}}}`) to
     `XDG_CONFIG_HOME/opencode/opencode.json`; `OPENCODE_CONFIG` is the
     config file override. `opencode mcp list --standalone` in 2.5.0
     starts its server and asks before the config plugin has loaded, so it
     printed "No MCP servers configured" even for its own entry; with the
     background service warm (a second call, on a scratch service port),
     `opencode mcp list` listed `✓ gimbal connected`. `opencode models
     --standalone` listed `local/gemma-4-e4b-q4` and
     `local/qwen4-35b-a3b-q4` beside `maya/…` and `maya-q4/…`.
   - **Hermes** (`~/.local/bin/hermes`, v1.0.3): `hermes config path`
     honours `HERMES_HOME` (its docs use it as the Hermes home).
     `hermes config set KEY VALUE` / `config unset KEY` run unattended;
     `hermes mcp add NAME --url URL` asks two or three questions (server
     authentication `[Y/n]`, a bearer token prompt if yes, then "Save
     config anyway?" or "Enable all tools?"), and `hermes mcp remove NAME`
     asks to confirm. Connect feeds the answers on standard input
     (`n`, then `y`/`y`; remove gets `y`), so it runs unattended. It wrote
     `mcp_servers.gimbal.url`. `hermes config set
     agent.disabled_toolsets '["web"]'` turns Hermes's own web toolset off
     without touching `.env`, so Hermes's Connect dialog has that check box
     (off by default).
5. **Scratch diffs:**
   - **Hermes:** copied `~/.hermes/config.yaml` (136,547 bytes, 2,217
     comment lines) into a scratch `HERMES_HOME`; never copied or read
     `.env` or `auth.json`. `hermes config set providers.local.base_url …`
     and `.name …`, and `hermes mcp add gimbal --url …` changed only those
     lines (`providers.local` with `base_url`/`name`, `mcp_servers.gimbal`
     with `url`); all 2,217 comment lines and every other line stayed.
     `hermes mcp remove gimbal` + `hermes config unset providers.local`
     returned the file to its original 136,547 bytes.
   - **OpenCode:** copied the real `opencode.json` read-only to
     `/tmp/gimbal-ai5-opencode-real.json` (never wrote the real one).
     Python and the Rust ordered parser both re-serialised it byte for
     byte unchanged with 2-space indent and trailing newline
     (`round_trips=true`). The real file has `maya` and `maya-q4` at
     `127.0.0.1:8080`; Connect kept both unchanged.
6. **Live Serve check (port 8443):** **not run** — per this run's
   instructions it is pending Claude's review with Kyle's yes. The
   identity headers are tested with stand-ins and documented from
   Tailscale's docs. Without the live check, the director trusts
   `Tailscale-User-Login` only on the uid-0 Unix socket.

## Decisions made during the build

- **OpenCode's tools entry is `mcp.servers.gimbal`**, not the brief's
  `mcp.gimbal`. Step 0 showed 2.5.0's own `opencode mcp add` writes
  `mcp.servers` and its runtime config plugin reads only
  `mcp.servers` (verified live: `opencode mcp.gimbal` alone made
  `mcp list` say none, `mcp.servers.gimbal` showed `✓ gimbal connected`).
  `provider.local` works as the brief says (OpenCode 2.5.0 migrates the
  deprecated `provider` key; `opencode models` listed the Local AI
  models). Disconnect removes `mcp.servers.gimbal` and empty parents.
- **Ordered JSON without serde_json `preserve_order`.** Enabling that
  feature workspace-wide reordered keys in many existing JSON outputs
  (Ollama request bodies, health answer, terminal JSON, UI test
  expectations). The ordered parser/printer in `gm-core` keeps the same
  bytes and exact formatting and is tested on the real file's shape.
- **Hermes's own web tools** are turned off with
  `hermes config set agent.disabled_toolsets '["web"]'` merged with any
  existing disabled toolsets; Disconnect removes `web` from that list (or
  unsets it when empty). Never touches `.env`.
- **Backups in the same second** get distinct names by waiting for the
  next second only when the timestamp already exists; names stay
  `FILE.gimbal-YYYYMMDD-HHMMSS`.
- **A failed connect through an app's command restores the backup** (or
  removes a newly made file) so a refusing stand-in leaves the file as it
  was.
- `nix/gimbal-ai.nix` needed no change (Tailscale is on
  `/run/current-system/sw/bin`, which the director's runner searches).

## Tests

- **gimbal-ai:** `tailnet::tests` (status parsing, Serve status ours vs
  another target, constant-time key check, SHA-256); `director::tests::
  tailnet_door_auth_routes_host_origin_and_log` (uid 0 door, routes,
  `/mcp/<app>` and `/mcp/gimbal` refused, Host/Origin, owner-only auth,
  key off refused for another account, log lines); `tailnet_key_holders_
  and_peer_uid` (key holders, tagged device, wrong key owner included,
  owner without key, uid 1000 refused, `key=yes`/`refused=key`);
  `tailnet_guard_and_problems_and_rule_life` (not signed in, HTTPS off,
  443 conflict with no serve command, serve command recorded, door tool
  guard refuses `http://192.168.1.1/` with local-pages on, off removes
  only our rule and checks status, AI off removes the rule);
  `tailnet_start_puts_the_rule_back` (start with `on`, rule missing).
- **gm-core:** `other_apps::tests` (OpenCode block context/output/
  attachment, real-file-shape roundtrip and other-provider bytes, comments
  fallback, removal, out-of-date added/removed/context, hand-edited,
  `connected.json` under lock, key format and SHA-256).
- **gm-system:** `other_apps::tests` (OpenCode connect/update/disconnect
  and backups; untracked names ask first; newest 5 backups; Claude connect
  with stand-in; Hermes connect/disconnect with stand-in and refusing
  stand-in restores).
- **gm-ui (private headless Mango, fake director):**
  `the_other_devices_group_has_its_rows`,
  `the_other_devices_switch_and_its_problem_line`,
  `the_key_is_shown_new_and_deleted_with_the_switch`,
  `connect_dialogs_show_each_apps_lines`,
  `opencode_connects_updates_hand_edits_and_disconnects`,
  `opencode_fallback_shows_the_block_with_copy`,
  `tools_connect_opens_the_same_dialog`; D16's
  `with_ai_off_nothing_agentic_exists_anywhere` and the AI tab walk still
  pass (new Local AI widgets are `agent-local-other-…`).
- **Checks:** see **The checks** at the end of this file.

## Live checks (scratch config folders, real programs)

No model was loaded or asked anything; only config writes and listings.

- **Scratch folders:** OpenCode
  `/tmp/gimbal-ai5-live2/opencode-xdg/opencode/opencode.json` (a copy of
  Kyle's real file), Claude Code `CLAUDE_CONFIG_DIR=/tmp/gimbal-ai5-live2/claude`,
  Hermes `HERMES_HOME=/tmp/gimbal-ai5-live2/hermes` (a copy of
  `config.yaml` only; no `.env`/`auth.json`). Real `claude` and `hermes`
  ran; OpenCode's edit was the JSON edit by design.
- **Results:**
  - OpenCode file gained `provider.local` (two made-up models with
    contexts/attachment and `baseURL http://127.0.0.1:13300/v1`) and
    `mcp.servers.gimbal` (`http://127.0.0.1:13300/mcp/opencode`), leaving
    `provider.maya` and `provider.maya-q4` at `127.0.0.1:8080` untouched.
    `opencode models` listed `local/gemma-4-e4b-q4` and
    `local/qwen4-35b-a3b-q4`; `opencode mcp list` (warm scratch service)
    showed `✓ gimbal  connected`.
  - Claude Code created `.claude.json` in the scratch folder;
    `claude mcp get gimbal` showed User config, Type http, URL
    `http://127.0.0.1:13300/mcp/claude-code`, Connected.
  - Hermes diff against the original scratch copy changed only
    `providers.local` (`base_url`, `name`) and `mcp_servers.gimbal`
    (`url`); 2,217 comment lines stayed. `hermes mcp list` showed
    `gimbal http://127.0.0.1:13300/mc… all ✓ enabled`;
    `hermes config get providers.local` showed the base_url and
    `Local AI (Gimbal)`.
- **The tailnet door live check:** **not run** (pending Claude's review on
  port 8443 with Kyle's yes). Identity headers are stand-in-tested only;
  no `tailscale serve` config was changed.

## Screenshots

Taken on a private headless Mango with the fake director and stand-in
address `https://desktop.example.ts.net/v1` (the temporary test was removed
before committing):

![The group with the switch off](ai5-shots/01-group-off.png)
![The group with the switch on](ai5-shots/02-group-on.png)
![The QR dialog](ai5-shots/03-qr.png)
![Connect OpenCode](ai5-shots/04-connect-opencode.png)
![Update OpenCode](ai5-shots/05-update.png)
![OpenCode fallback with Copy](ai5-shots/06-fallback.png)

## What Kyle should try after updating

0. Restart the director: `systemctl --user restart gimbal-ai` (the user
   unit has no restart trigger). `gimbal update` installs the new build.
1. **Connect OpenCode:** AI → Local AI → **Use from other apps and
   devices** → OpenCode → **Connect…** → confirm the shown lines and press
   **Connect**. Open `opencode.json` or run `opencode models`: the models
   show as `local/<name>` with **Local AI (Gimbal)** as the provider, and
   `opencode mcp list` shows `gimbal` connected. `maya` and `maya-q4` stay
   as they were. A dated backup is beside `opencode.json`.
2. **Turn on the switch and try the address from the laptop or phone:**
   turn on **Use from my other devices**, scan **Show QR code** or copy
   `https://<computer>.<tailnet>.ts.net/v1`, and open `/v1/models` or use it in
   a phone app. For a phone app that insists on a key, turn on **Also let
   others use it with a key** and copy the key.
3. **Disconnect:** on OpenCode's row press **Disconnect…**; only
   `provider.local` and `mcp.servers.gimbal` are taken out (a backup is
   kept), and `maya`/`maya-q4` remain.
4. **Live Serve review:** with your yes, check the tailnet door on port
   8443: a scratch director's socket, `tailscale serve --bg --https=8443
   unix:…`, one request from the laptop/phone, the headers the director got
   and the peer uid, then `tailscale serve --https=8443 off` and confirm
   `tailscale serve status` says `No serve config`.

## Left for after this build

- The live Serve identity check on 8443 (pending review with Kyle's yes).
- Kyle's own OpenCode/Hermes configs are untouched; he presses Connect
  after the release.
- Speech (AI9), recommendations/installing models (AI6, AI7), and apps
  beyond OpenCode, Claude Code and Hermes remain out of scope.


## r1 (Dec 17, 2026): F1–F4

Brief `AI5-r1-fixes.md`, built on `606dc5e` (AI5).

- **F1: a failed start doesn't turn sharing off.**
  - `tailnet.set {on: true}` from the person keeps the old behaviour: a
    problem saves `on: false` with `key_sha256: null` and reports the
    `problem` line.
  - At director start with `on`, a problem leaves the saved `on` and
    `key_sha256` alone. `tailnet.get` reports `on: true` with the `problem`
    line and no address, the socket is not open, and a single retry loop
    tries again every 30 s (`Config::tailnet_retry`, 30 s by default; tests
    shorten it), quietly. On success it opens the door, clears the problem
    and sends a `settings` event. A 443 `/` conflict is treated the same
    and the other rule is never touched.
  - Turning off cancels the retry. A `tailnet_op` async mutex serializes
    check/open/off/retry, so a second start or a `tailnet.set` while one
    attempt runs can't start another loop or bind the socket twice.
    `tailnet.get`/`tailnet.set` wait for the first start attempt to finish
    (and `tailnet.get` never reads half-updated state).
  - Tests: `tailnet_start_failure_keeps_settings_and_retries_until_ready`
    (settings and key hash kept, `on: true` + problem, no serve command;
    then Running -> serve recorded, problem clears, settings event),
    `tailnet_off_cancels_a_waiting_retry`, and
    `tailnet_start_conflict_keeps_settings_and_retries`. The existing
    person's-turn-on refusal tests still pass.
- **F2: no copying a backup back over an app's live file.**
  - Claude Code's `connect` and `disconnect` no longer call `restore` on a
    refused `claude mcp …` command; the failure is reported as before and
    the backup is kept.
  - Hermes's Connect undo runs only the steps that succeeded, with Hermes's
    own commands in the brief's order: `hermes mcp remove gimbal` (with
    `y`), `hermes config unset providers.local`, and for the web check box
    `hermes config set agent.disabled_toolsets` back to the list read
    before Connect. Disconnect uses the same undo-only-what-succeeded
    pattern with the reverse commands from its saved record. Neither
    copies the backup back or deletes it. If an undo step fails, the error
    says "Hermes's settings may be half changed; a copy is at PATH."
    (the copy's path). OpenCode's atomic JSON edit keeps `restore`.
  - Tests: `claude_refusal_keeps_another_writers_change_and_the_backup`,
    `hermes_refusal_undoes_only_the_succeeded_steps_and_keeps_the_backup`
    (commands end with `config unset providers.local`, config has no
    `providers.local`, backup kept),
    `hermes_refusal_with_a_failed_undo_says_the_settings_may_be_half_changed`,
    `hermes_web_checkbox_undo_puts_the_toolsets_back`, and the existing
    Hermes refusal test now also checks the backup stays.
- **F3: turning off removes only our `/` rule.**
  - `tailnet_remove_rule` runs `tailscale serve --https=443
    --set-path=/ off` only when 443 `/` still points at our socket (never
    `--https=443 off`), then reads `tailscale serve status --json` again.
    If our rule is still there it logs `tailnet rule_left=yes` and sets
    the problem line "Tailscale didn't remove the rule. Turn it off with:
    tailscale serve --https=443 --set-path=/ off".
  - Tests: `tailnet_off_removes_only_our_path_and_reports_a_leftover` (the
    status has our `/` and `/other`; only `--set-path=/ off` is run; a
    leftover logs `rule_left=yes` and shows the problem), and the existing
    rule-life tests assert the new command and never the old one.
  - **`tailscale serve --help` finding (1.106.4, read-only):** it lists
    `--https value`, `--bg`, `--set-path value` ("Appends the specified
    path to the base URL for accessing the underlying service") and Unix
    socket targets (`unix:/path`), plus `serve status [--json]` and the
    subcommands `status`, `reset`, `drain`, `clear`, `advertise`,
    `get-config`, `set-config`. The `off` form isn't printed in `--help`
    (it was already the CLI's documented removal form); no command that
    changes serve config was run in this build. `tailscale serve status
    --json` was `{}`.
- **F4: a switch for found tools on other devices.**
  - Settings `tailnet.found_tools` defaults to true, and a missing field in
    old settings reads as true. `tailnet.get` includes `found_tools`;
    `tailnet.set` accepts optional `found_tools` and leaves it unchanged
    when absent. Changing it while on touches neither the serve rule nor
    the key.
  - The tailnet door's `/mcp` with `found_tools` off lists only Gimbal's
    own tools (`Source::Own`); `tools/call` for a found/added tool gets
    the same `-32602 Unknown tool: NAME`, and its `tool` log line carries
    `refused=found_tools`. This computer's `127.0.0.1 /mcp` and `/mcp/<app>`
    are unchanged.
  - Gimbal Manager's **Use from other apps and devices** has
    `agent-local-other-found-tools`, title **Share tools found on this
    computer**, the exact subtitle, below the tools address for other
    devices and visible only while **Use from my other devices** is on.
    Toggling sends `tailnet.set` with `found_tools`; it is hidden with AI
    off.
  - Tests: `tailnet_found_tools_defaults_to_true`,
    `tailnet_door_found_tools_switch_filters_shared_and_added` (shared and
    added stand-ins, both door and local `/mcp`, log refused, missing-field
    settings reads true), `tailnet_found_tools_switch_keeps_the_rule_and_key`
    (optional field, persistence, no serve command), gm-ui's
    `the_found_tools_switch_shows_with_the_door_and_sends_found_tools`,
    `the_found_tools_switch_does_not_show_with_ai_off`, and updated rows /
    other-devices checks.

Decisions made during r1: the retry loop waits one interval before its first
retry (the initial attempt already ran at start); a failed start reports
`on: true` with `address: null` until the door opens; `found_tools` is
saved with every `tailnet.set` and remembered while the switch is off;
Hermes's web-tools undo always uses `config set agent.disabled_toolsets`
with the saved JSON list (even `[]`) as the brief says.

## r2 (Dec 17, 2026): G1–G2, the door becomes a local port

Brief `AI5-r2-fixes.md`, built on `df71a69` (AI5 r1). G1 is the code and
G2 the docs/notes.

### The live check that led to r2 (Dec 17, with Kyle's yes)

Claude ran it with a release build of `df71a69`; names and logins are left
out here (placeholders `alice@example.com` and `desktop.example.ts.net`).

- **Turning the door on failed** with Tailscale's own words:

  > sending serve config: 401 Unauthorized: must be root to serve a path or
  > Unix socket

  So `tailscale serve … unix:/…/tailnet.sock` needs root. Kyle's user is
  only Tailscale's operator, and Gimbal never runs as root for this. The
  failure path itself worked: the problem line was shown, the switch went
  back off, the socket was removed, and nothing was left in serve.
- **The same check, with a probe server on a local port**
  (`tailscale serve --bg --https=8443 http://127.0.0.1:PORT`, which the
  operator *may* do), showed:
  - **Who connects:** Tailscale's connection to the local port comes from a
    socket owned by **uid 0** (tailscaled). Its owner is found in
    `/proc/net/tcp` by the port pair: the peer's local port is our client
    port, and its remote port is our listening port. A direct local request
    came from uid 1000.
  - **The identity header:** `Tailscale-User-Login` arrived with the
    owner's login. A client-sent `Tailscale-User-Login:
    mallory@example.com` was **replaced**, and only one copy arrived.
    `Tailscale-User-Name` was set too, and `X-Forwarded-For` held the
    client's Tailscale address.
  - **Host:** it arrives as the client sent it, `NAME.ts.net:8443` on that
    port. On 443 it is `NAME.ts.net`, which the current Host check accepts.
  - **Removal:** `tailscale serve --https=8443 --set-path=/ off` (r1's F3
    form) worked and left "No serve config".

### What r2 built (G1)

- **The door listens on `127.0.0.1:13304` while open** (loopback only,
  never `0.0.0.0` or the Tailscale address), and stops listening when the
  door closes. It replaces the Unix socket, both `dirs.tailnet_socket()`
  and `tailnet.sock` are gone. If 13304 is taken, the problem line is
  "Port 13304 on this computer is in use by another program, so other
  devices can't be let in."; F1's rules apply (a person's turn-on goes back
  off; a start retries).
- **The serve rule** is `tailscale serve --bg --https=443
  http://127.0.0.1:13304`. Ours means 443's `/` proxies to exactly
  `http://127.0.0.1:13304` (also accepted: `127.0.0.1:13304` and
  `http://localhost:13304`). r1's conflict problem, `--set-path=/ off`, and
  `rule_left` are unchanged.
- **The peer check** reads `/proc/net/tcp` and `/proc/net/tcp6` for the
  established row whose local end is `127.0.0.1:<client port>` and whose
  remote end is `127.0.0.1:13304`, and takes its uid. Only uid 0
  (tailscaled) is answered; no row or any other uid gets 403 "This door is
  only for Tailscale." `Config::peer_check` now takes the peer's
  `SocketAddr` and our port; the real check is the `/proc/net` lookup. The
  pure parser `tailnet::proc_tcp_uid` takes the file's text.
- **The two doors stay apart:** `127.0.0.1:13300` stays `Conn::Local`; a
  request there carrying `Tailscale-User-Login` is local and the header
  means nothing. The door's listener gives `Conn::Tailnet`.
- The address guard, routes, Host/Origin, owner and key rules, F1 retries
  and F4 `found_tools` are unchanged.

### Decisions made during r2

- The doc's door description and port list say `127.0.0.1:13304`; the r1
  history above keeps its Unix-socket wording except for the step 0 item 3
  correction.
- The tailnet tests take a shared async lock because they bind the one
  fixed loopback port 13304; everything else still runs in parallel. Each
  tailnet test waits for the listener to close before releasing the lock.
- The real loopback test checks `tailnet::peer_uid_from_proc` finds this
  user's uid for a live connection to the door, and that an HTTP request
  from this process (uid not 0) gets the 403 and logs `refused=peer`.

### Still untested live

- A request through the door from another device of the same account.
- A request from another account.
- A request from a tagged device.

(Claude repeats the live check on port 8443 afterwards; this build ran no
`tailscale serve` command that changes config and no `tailscale status
--json`.)

## The checks

`scripts/check.sh` passed on the final tree: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`, `cargo test
--workspace` on a private headless Mango (1,221 passed, 0 failed, 1 ignored
— the existing ignored polkit test; gm-ui 327), `cargo build --workspace
--release`, and `cargo deny check` (advisories, bans, licenses and sources
ok; `qrcodegen` MIT and `sha2` MIT/Apache-2.0 pass). In this shell the
existing gm-system sandbox terminal test (`an_installers_questions_are_
answered_through_its_own_terminal`) timed out at its 30 s check under
parallel test threads (it passed alone and at 10 s), so this run used
`RUST_TEST_THREADS=1`; it also set `LD_LIBRARY_PATH` for `libpulseaudio`
(the local Cargo build's RPATH did not include it for the
`env_clear()`'d `exit_node_cmd` test) and put the store's `cargo-deny` on
`PATH` (`cargo deny` isn't installed as a cargo subcommand in this
shell). On a normal `nix-shell` with the project's dev inputs those are
environment matters, not code matters.

**r1 checks (Dec 17, 2026):** `scripts/check.sh` passed on the r1 tree:
fmt, clippy `-D warnings`, the workspace tests on a private headless Mango
(1,234 passed, 0 failed, 1 ignored — the existing ignored polkit test;
gm-ui 329), the release build, and `cargo deny check` (advisories, bans,
licenses and sources ok). The shell had to unset the inherited
`OPENCODE_CONFIG` (it pointed at a real config, which one existing
assistant test copies when set; with it unset the test checks no fakes
leak), and added the store's `dpkg-deb`, `mksquashfs`, `bwrap` and
`secret-tool` to `PATH` for the gimbald and sandbox tests. No real config
was changed (the scratch copy created by that test was deleted).

**r2 checks (Dec 17, 2026):** `scripts/check.sh` passed on the r2 tree:
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D
warnings`, the workspace tests on a private headless Mango (1,238 passed,
0 failed, 1 ignored — the existing ignored polkit test; gm-ui 329; the new
tests: `proc_net_tcp_finds_the_matching_established_owner`,
`tailnet_real_loopback_peer_finds_this_users_uid_and_refuses`,
`tailnet_port_taken_person_turn_on_goes_back_off`,
`tailnet_port_taken_start_retries_until_free`), the release build, and
`cargo deny check` (advisories, bans, licenses and sources ok). Environment
matters in this shell (not code): the Nix GCC wrapper and pkg-config wrapper
on `PATH`, `PKG_CONFIG_PATH` from the store's `lib/pkgconfig` folders,
`LIBRARY_PATH` for `libxkbcommon` (linked directly), `LD_LIBRARY_PATH` for
`libpulseaudio`, the store's `cargo-deny`, `dpkg`, `squashfs-tools` and
`bubblewrap` on `PATH`, `OPENCODE_CONFIG` unset, and `RUST_TEST_THREADS=1`.
No `tailscale serve` command that changes config and no `tailscale status
--json` was run; nothing was left listening on `127.0.0.1:13304` after the
tests.

## Live check of r2 (Claude, Dec 17, with Kyle's yes)

A release build of `9c1dab5` ran as a scratch director: its own port (13399), scratch `XDG_*` folders, and AI on in a scratch `agents.json`. A stand-in `tailscale` on its `PATH` passed every command to the real Tailscale 1.106.4, except that it turned `--https=443` into `--https=8443` and read `:8443` back as `:443`, so Kyle's port 443 was never touched. The requests were sent from this desktop to its own `https://NAME.ts.net:8443/`: the laptop has no SSH key on this desktop. Names are left out here.

- `tailnet.set {on: true}` ran `serve status --json`, then `serve --bg --https=8443 http://127.0.0.1:13304`. `tailscale serve status` showed `/ proxy http://127.0.0.1:13304`, tailnet only, and the director listened on `127.0.0.1:13304`.
- **Through Tailscale** (with `Host: NAME.ts.net`, as on 443):
  - `/health`, `/v1/models` and `/mcp` `tools/list` gave 200;
  - a forged `Tailscale-User-Login: mallory@example.com` still gave 200 as the owner, because Tailscale replaces it;
  - `/mcp/gimbal` and `/mcp/opencode` gave 403 "The tailnet address only serves the models and /mcp for tools.";
  - `Host: NAME.ts.net:8443` gave 403 "This address answers only as NAME.ts.net." (expected on this test port only);
  - an `Origin` of another site gave 403 "Requests from web pages aren't allowed."
- **Directly on `127.0.0.1:13304`** as this user (uid 1000), with or without a forged login header: 403 "This door is only for Tailscale."
- **The key** (a throwaway `gai-…` key, its SHA-256 sent with `tailnet.set`):
  - the owner without a key, and the owner with the right key: 200;
  - a wrong key, or `Basic` auth: 403 "The key is wrong.";
  - with the key off again, the owner sending a key: 200.
- **`found_tools: false`:** accepted, and reported by `tailnet.get`. The scratch director had no found tools, so the list was empty either way.
- **The log:** each request had a `via=tailnet` line, with `login=owner`, `key=yes`, or `refused=route|host|origin|peer|key`. The owner's login appears nowhere in the log.
- **Off:** it ran `serve --https=8443 --set-path=/ off`. `tailscale serve status` was "No serve config" (`{}`), and 13304 was closed.
- **Stop and start:**
  - stopping the director (SIGTERM) with sharing on took the rule out, and the settings kept `on: true`;
  - starting it again put the rule back;
  - turning it off and stopping it left "No serve config".

Not checked live:
- a request from another device of the same account (only this desktop's own requests went through Serve);
- another account;
- a tagged device;
- a found tool hidden by `found_tools` over the real door (the unit tests cover it).

## Released (Dec 17, 2026)

Kyle: "Release AI5". Released as Gimbal Manager 0.64.0: tag `v0.64.0` at `22823d0`.
- What's in it: AI5 `606dc5e`, r1 `df71a69` and r2 `9c1dab5`, built by OpenCode (`alibaba-token-plan/deepseek-v4.1-flash-1214`) and reviewed by Claude; Claude's live-check notes `b09a406`; the version bump `22823d0`.
- `scripts/check.sh` passed on the tag: 1,238 passed, 0 failed, 1 ignored, private headless Mango.
- gimbal-nix main = stable = `34b2114` (input bump, What's new 0.64.0, and "Gimbal OS 126e185." under 0.63.0).
- Kyle's system built with it (`gimbal-manager-0.64.0`), not switched.
- Package cache: gimbal-cache `5bea691`, 14 paths, verified from Pages.

After `gimbal update`:
1. Restart the director (`systemctl --user restart gimbal-ai`).
2. Connect OpenCode, and see "Local AI (Gimbal)" in its model list.
3. Turn on **Use from my other devices**, and open the address on the phone.
4. Disconnect.

Not checked live before the release: a request from another device of the same account, another account, and a tagged device.
