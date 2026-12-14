# AI8: the tools address, SearXNG, Camofox, the online keys, found tools

Brief: `gimbal-manager-prompts/AI8-tools.md` (Dec 13, 2026), on 0.55.0.
Part A in gimbal-manager, Part B in gimbal-nix. Built Dec 13, 2026.

## What was built

**Part A (gimbal-manager)**

- `crates/gimbal-ai/src/tools.rs`: `tools.json` (schema 1) under an `flock`,
  the keyring (`secret-tool` attributes `service gimbal-ai-tool`), the tool
  name rule (`<server>_<tool>`, 64 chars, ASCII letters/digits/`_`), the
  backend orders, Found on this computer (Claude Code's user-level
  `mcpServers`, OpenCode's `mcp`, Hermes's `mcp_servers`; a JSONC reader and
  a small YAML reader for `mcp_servers`, since no YAML crate is in
  `Cargo.lock`), and the address guard (`check_public_url`).
- `crates/gimbal-ai/src/director/mcp.rs`: the MCP server on `/mcp` and
  `/mcp/<app>`, both revisions plus `server/discover`, the director's own
  tools, backends (SearXNG, Tavily, Brave, Exa, Firecrawl, Camofox), the
  Camofox tools, the guard, and the `tool` log line.
- `crates/gimbal-ai/src/director/mcp_client.rs`: the client side (stdio and
  HTTP) for shared servers, both revisions, the tool-list cache, idle stop.
- `crates/gimbal-ai/src/director/net.rs`: HTTP through `curl -K -`, so a URL,
  header or key never appears in argv.
- `crates/gimbal-ai/src/director/control.rs`: `tools`, `tools.test`,
  `tools.found`, `tools.list {app, all}`.
- `crates/gm-ui/src/ai_tools.rs`: the Tools section (local tools with
  Install/Test/Remove and the address with Copy; the online keys; the two
  default dropdowns; Advanced's local-pages switch; Found on this computer
  with Share with all apps; each app's tools, Choose tools…, and How to add
  it), every widget named `agent-tools-…`.
- `crates/gm-ui/src/local_ai_director.rs`: the director runs for "AI on and
  (a model or a tool set up)"; the local tools' markers and units follow AI
  and their recipe.
- gimbald: `SetAiLocalPages(bool)`, polkit
  `io.github.kcanady21.gimbal.ai-local-pages` with `allow_active` =
  `auth_admin` (not `_keep`), and `/etc/gimbal/ai-tools.json` (root, 0644).
- gm-system: `set_ai_local_pages`.
- `gimbal-ai serve --port N` was broken by its own argument filter (the port
  value counted as a word); fixed.

**Part B (gimbal-nix)**

- `packages/camofox/camoufox.nix`: Camoufox 152.0.4-beta.30 from upstream's
  own release, `autoPatchelfHook`, `patchelf --no-clobber-old-sections` (its
  "relrhack" layout segfaults otherwise), Firefox's runtime libraries, and a
  `version.json` the release archive lacks.
- `packages/camofox/default.nix`: `@askjo/camofox-browser` 1.19.0 with
  `buildNpmPackage`, no postinstall download, and a wrapper that sets port
  13302, `127.0.0.1`, the Camoufox binary, and the cache folder.
- `recipes/searxng.nix` and `recipes/camofox.nix`: user units gated by
  `~/.config/gimbal-ai/tools/*.on`; SearXNG's first start writes its
  `settings.yml` (0600, a fresh secret) and never overwrites one;
  `recipes/index.nix` and `recipes/default.nix` entries.
- `checks/ai-tools-recipes.nix`: the units, markers and index, and both
  packages built; SearXNG actually answers on 13301 in the check.

## Step 0's answers

- **MCP.** 2026-07-28 is stateless: every request carries `_meta` and
  `MCP-Protocol-Version`; `server/discover` answers `supportedVersions`,
  `capabilities`, `serverInfo` and the caching fields (`ttlMs`,
  `cacheScope`); a version it doesn't speak gets 400 with `-32022`; header
  and body must agree (`-32020`). `GET` is gone; `DELETE`/sessions gone.
  2025-11-25 adds `initialize`/`notifications/initialized`, an optional
  `Mcp-Session-Id`, `GET` for a stream (405 is allowed), and a JSON body
  instead of a stream. `tools/list` carries `inputSchema` (a JSON Schema
  object), `annotations`; a result may carry `structuredContent`,
  `isError`. Newer than 2026-07-28 has not been published, so building went
  on.
- **What the apps send.** Claude Code is not installed on this desktop (only
  Claude Desktop), so it was not recorded; the brief's Claude Code run needs
  Kyle's subscription and was left to him. OpenCode 2.4.4 sends
  `initialize` with protocolVersion `2024-11-05`, then
  `notifications/initialized`, `tools/list`, `tools/call`; it accepts
  2025-11-25 and needs no session. Its tools/list validation required the
  2026-07-28 caching fields on modern results (`ttlMs` and `cacheScope`) —
  found live, then added.
- **`rmcp`.** Current is 3.13.0 (Dec 9, 2026), tokio + hyper compatible,
  and it speaks both revisions; it would add a large dependency tree and
  choose the protocol revisions for us, so the director's server and client
  stay hand-written (as decision 1 says).
- **Camofox 1.19.0.** `POST /tabs {userId, sessionKey, url}` → tabId and the
  final url; `GET /tabs/:id/snapshot?userId&offset` (accessibility text with
  `e1` refs, `truncated`, `nextOffset`); `POST /tabs/:id/click {ref}`,
  `/type {ref, text, pressEnter}`, `/scroll {direction, amount}`, `/back`;
  `DELETE /tabs/:id?userId`; `POST /tabs/:id/evaluate {expression}` returns
  `{ok, result}`, used for the page text (`document.body.innerText`).
  `userId` separates sessions (its own cookies and tabs). Env:
  `CAMOFOX_PORT`, `CAMOFOX_BIND_HOST`, `CAMOUFOX_EXECUTABLE` (the bundle),
  `CAMOFOX_ACCESS_KEY`/`CAMOFOX_API_KEY` (unused; loopback only). Every
  director browser tool maps to one of these; none was dropped.
- **SearXNG** (`0-unstable-2026-10-25` in Gimbal's pinned nixpkgs):
  `/bin/searxng-run` is Flask's own server (no uWSGI). `SEARXNG_SETTINGS_PATH`
  points at a `settings.yml` with `use_default_settings: true`,
  `server.bind_address 127.0.0.1`, `server.port 13301`, `server.secret_key`,
  `server.limiter false`, `search.formats [html, json]`; the JSON answer has
  `results[].title`, `url`, `content`.
- **Online APIs** (doc URLs recorded): Tavily `POST /search` and `/extract`
  (Bearer; 401 bad key, 432/433 limit) — docs.tavily.com; Brave
  `GET /res/v1/web/search` (`X-Subscription-Token`; 401/429) —
  api-dashboard.search.brave.com; Exa `POST /search` and `/contents`
  (`x-api-key`; 401, 402 out of credits) — docs.exa.ai; Firecrawl
  `POST /v2/search` and `/v2/scrape` (Bearer; 402 credits) —
  docs.firecrawl.dev. Each maps to the same plain-words failure.
- **Settings shapes** (for Found on this computer and How to add it):
  Hermes `mcp_servers.<id>` with `command`/`args`/`env` or `url`/`headers`;
  OpenCode `mcp.<id>` with `type: local` and `command` as a list +
  `environment`, or `type: remote` + `url` + `headers`; Claude Code
  `mcpServers.<id>` with `command`/`args`/`env` or `type: http`/`url`.

## Live checks (scratch XDG folders, scratch tools.json, a scratch OpenCode config)

- **Both revisions, by curl.** `initialize` (2025-11-25) then `tools/list`
  on `/mcp/opencode`: `web_search`, `read_page` and Camofox's seven tools.
  `server/discover` with `MCP-Protocol-Version: 2026-07-28`:
  `supportedVersions: [2026-07-28, 2025-11-25, 2025-06-18]`. `GET /mcp`:
  405.
- **A real search and page read.** SearXNG and Camofox from Part B's builds on
  13301 and 13302, the director on 13403:
  - `web_search "Gimbal OS"` → 3 results, first
    "DJI Osmo Series – Handheld Gimbals & Accessories" (SearXNG, 945 ms);
  - `read_page https://example.com` → its text (Camofox, 662 ms);
  - `browser_open https://example.com` → a tab id and the final URL
    (147 ms).
  Log: `tool app=opencode tool=web_search answered=searxng ms=945 ok=ok`,
  `tool … tool=read_page answered=camofox ms=662 ok=ok`.
- **The guard.** `read_page http://127.0.0.1:13302/health` →
  `isError: true`, "Gimbal's tools don't open pages on this computer or your
  home network."; Camofox stopped → "Camofox didn't answer. Start it in
  Gimbal Manager → AI → Tools."
- **A shared stdio server.** A fake MCP stdio server shared as `artcraft`:
  `tools/list` gave `artcraft_echo`, `tools/call` gave `echo: hello`, the log
  said `answered=artcraft`, and `tool-lists.json` cached the list by the
  command and its file's mtime.
- **A real OpenCode run** (Ollama Cloud DeepSeek 4.1 Flash, a scratch
  `OPENCODE_CONFIG` whose only MCP entry is `/mcp/opencode`, `--standalone`):
  it connected (legacy handshake), listed the tools and called
  `gimbal.web_search` for "Gimbal OS"; the log line is
  `tool app=opencode tool=web_search answered=searxng ms=611 ok=ok`. It
  reported the first title and URL. Its session also noted that some SearXNG
  results had `http:///go/v1/…` URLs (an upstream engine's redirect, not the
  director).
- **Claude Code:** not installed on this desktop (only Claude Desktop); the
  run needs Kyle's subscription. Left for Kyle, as the rules require.
- **Camoufox ran from the Nix store** (`/nix/store/…-camoufox-152.0.4-beta.30`),
  via `CAMOUFOX_EXECUTABLE`, with no download at run time. Its first build
  crashed in `libgkcodecs.so`'s initializer until `patchelfUnstable` with
  `--no-clobber-old-sections` (Firefox's relrhack) was used.

## Tests

- `gimbal-ai`: `tools::tests` (7), `director::net` (3), `director::mcp`
  (4) — both revisions, the error codes, the guard's IPv4/IPv6 ranges, the
  root-only switch (a scratch `ai-tools.json`; the same setting in
  `tools.json` is ignored), tools.json under its lock, Found's three shapes,
  the JSONC and YAML readers, `tool` names.
- `gimbald`: `ai_tools::tests` — the file is 0644 and the policy's active
  answer is `auth_admin`, never `auth_admin_keep`.
- `gm-ui`: `the_tools_section_has_every_row`,
  `installing_searxng_writes_the_recipe_the_marker_and_starts_it`,
  `a_key_is_saved_and_removed`, `the_default_search_tool_is_offered_and_kept`,
  `found_servers_are_listed_and_sharing_asks`; the AI tab's sidebar now says
  Assistant, Local AI, Tools; the D16 walk still passes with AI off.
- `scripts/check.sh`: its output is at the end of this file.
- gimbal-nix: `nix flake check` and
  `nix build .#checks.x86_64-linux.ai-tools-recipes`.

## Still to check by hand

- A real Claude Code run (`--mcp-config`, `--strict-mcp-config`) — Kyle's
  subscription.
- The local-pages switch with the real password prompt (gimbald's polkit
  action), which needs root.
- The recipes installed through Gimbal Manager, which rebuilds Kyle's system.
- Screenshots of the Tools section in each state (the live app run was on a
  private display; not taken).

## The checks

- `scripts/check.sh` (gimbal-manager, `nix-shell rust-gtk.nix`, Rust 1.95.0):
  exit 0, "all checks passed" — fmt, clippy `-D warnings`, the tests on a
  private headless Mango, the release build and `cargo deny check`. The UI
  tests ran on a private display (`headless.sh: private headless Mango`) and
  `gtk4-broadwayd` was gone afterwards.
- `nix flake check` (gimbal-nix, clean tree): exit 0, "all checks passed!",
  including the VM checks and `ai-tools-recipes`.
- `checks/apps.sh` (gimbal-nix): the app index evaluates.
- Nothing was left listening on 13301–13302 or 13400–13499 and no Camofox,
  SearXNG or test director stayed behind. The director on 13300 is Kyle's own
  (the installed 0.55.0, running before this work).

## What differs from the brief

- **Installing a local tool** runs gimbald's recipe job, but the Tools page
  shows a one-line note ("Installing SearXNG…", then the job's message) and
  redraws; it doesn't show the job's progress lines as the Store does.
- **Found on this computer** is read straight from the apps' files by Gimbal
  Manager, so Share can move the values that look like secrets into the
  keyring. The socket's `tools.found` therefore sends no secret *values*,
  only their names.
- **Camofox's page text** for `read_page` is `document.body.innerText`
  through `POST /tabs/:id/evaluate`, then the tab is closed; its snapshot
  (with refs) is the browser tools' own route.
- **A legacy stdio server** that ignores `server/discover` (no answer) is
  still tried with `initialize`, as the spec's stdio probe says.
- **Claude Code** is not installed on this desktop, so its real run is
  Kyle's to do; OpenCode's was run.

## r1: the review's fixes

Review: `AI8-r1-fixes.md` (Dec 13, 2026).

- **F1.** Every address Camofox reports is now checked, in every answer that
  carries one: `read_page`'s `location.href`, `snapshot`'s `url`, and
  `type`'s and `scroll`'s `url` (open, click and back did already). A refused
  one closes the tab, forgets it and gives back the refusal instead of the
  text. Tests: `a_page_that_moves_to_a_local_address_is_refused` and
  `every_browser_tool_checks_the_address_it_gets_back`, against a fake
  Camofox that answers a private address (it checks the `DELETE`s).
- **F2.** The address is read the way a browser reads it: tab, CR and LF
  dropped; `\` as `/` for http(s); a user name or password refused; an
  all-digit or `0x` host is the IPv4 address it stands for; a trailing dot
  dropped. `clean_url` rebuilds it and Camofox is given that string.
  Tests in `tools`: `http://127.0.0.1\@example.com/`,
  `http://example.com@127.0.0.1/`, `http://127.0.0.1%09/`,
  `http://[::ffff:127.0.0.1]/`, `http://2130706433/`, `http://localhost./`
  and `0x7f000001`, with a public one still allowed.
  Live: `read_page` on `http://127.0.0.1\@example.com/` and `browser_open`
  on `http://example.com@127.0.0.1/` through `/mcp` (a real Camofox, on
  13302) were both refused, and Camofox's log gained no new tab.
- **F3.** A shared server's `content` array goes back unchanged (pictures,
  audio, resource links, embedded resources), with `isError` and
  `structuredContent`; the text is still joined for the log.
  Test: `shared_content_keeps_pictures_and_resource_links` with a fake stdio
  server returning an `image` and a `resource_link`.
- **F4.** One lock per server (`Arc<Mutex<Running>>`), the map's lock held
  only to find or insert; `mcp::tick` runs in `spawn_blocking`; the guard's
  DNS lookup moved into the blocking work (`read_page` and `browser_open`).
  Test: `one_slow_server_does_not_hold_up_another` (2 s slow server, the
  quick one answers under 2 s).
- **F5.** The tests the brief listed now exist: `director::mcp` has 16:
  both revisions and OpenCode's recorded `initialize` (2024-11-05 →
  2025-11-25), `server/discover`, a wrong `MCP-Protocol-Version` (`-32022`),
  `Mcp-Method` mismatch (`-32020`), `GET`/`DELETE` 405, Host and Origin 403,
  unknown app 404, per-app switches, `-32601`, `-32602` (an unknown tool and
  each missing argument), `isError`, every backend against a local fake HTTP
  server (Tavily, Brave, Exa, SearXNG, Firecrawl; the key in its own header;
  a bad key; out of credit; a silent server), the `tool` line with neither
  query nor URL, `tools.json` read again on change, and a shared server's
  failure in `tools`. `director::mcp_client` has 2: start, list, call,
  restart once after dying, idle stop, the cache by the file's mtime; and
  two servers not blocking each other.
- **F6.** Claude Code **is** installed (`~/.config/Claude/claude-code/
  2.1.345/6a14abf06806/claude`). That first attempt answered "Not logged
  in", which r2 found was that run's environment, not the CLI: see **r2**
  below for the run that went through with Kyle's normal HOME. Screenshots of the
  Tools section are in `docs/notes/ai8-shots/` (nothing set up;
  SearXNG installed with a key and Found on this computer; Choose tools…).
  They were taken on a private headless Mango with a scratch fake source:

  ![Nothing set up](ai8-shots/tools-nothing.png)
  ![SearXNG, a key, Found on this computer](ai8-shots/tools-searxng-key-found.png)
  ![Choose tools…](ai8-shots/tools-choose.png)
- **F7.** A missing `query`, `url`, `tab` or `text` is JSON-RPC `-32602`
  again, for the director's own tools (`CallFail`).
- **F8.** Camofox has its own key now: the wrapper in `packages/camofox`
  writes `~/.config/gimbal-ai/tools/camofox/access-key` on first start
  (0600, fresh, never overwritten) and exports `CAMOFOX_ACCESS_KEY`; the
  director reads it and sends `Authorization: Bearer …` through
  `curl -K -`. `checks.ai-tools-recipes` starts Camofox and checks the file's
  mode, a 401 with no key, and not-401 with it.
- **F9.** `mcp_client::state` answers the last failure (start, list or call),
  kept in `tool_errors`; `tools` shows it. Test:
  `a_shared_servers_failure_is_reported`.
- **F10.** Expired keys are dropped in `tick` (`prune_tool_keys`).
- **F11.** The address row shows the director's own address from `tools`
  when it answers (13409 in the screenshot), and How to add it builds the
  same port.
- **F12.** Install and Remove go through the Store's `run_then` job, so
  they show the same progress dialog (and the Library's "In progress")
  as Maya's setup; a one-line note remains for the fake source.

Checks after r1: `scripts/check.sh` and `nix flake check` (below).

- `scripts/check.sh` after r1: exit 0, "all checks passed" (fmt, clippy
  `-D warnings`, the tests on a private headless Mango, the release build,
  `cargo deny check`).
- `nix flake check` after r1 (F8): exit 0, "all checks passed!", including
  `ai-tools-recipes` with the access-key check.
- Nothing was left listening on 13301–13302 or 13400–13499, and no Camofox,
  SearXNG or test director stayed behind; the director on 13300 is Kyle's
  own 0.55.0.

## r2: the last fixes

Review: `AI8-r2-fixes.md` (Dec 13, 2026).

- **G1.** Each of the director's own tools now gives a `structuredContent`
  that holds everything its text part says, because Claude Code shows the
  structured answer in place of the text:
  - `read_page`: `text` (the same chunk as the text content) with `offset`,
    `total` and `next_offset` for where it stopped;
  - `browser_snapshot`: `snapshot` (the same text with its refs);
  - `browser_click` and `browser_type`: a small shape of their own
    (`clicked`/`typed` and `url`) instead of Camofox's raw answer;
  - `web_search`: `results`, as before.
  Test: `structured_answers_hold_the_page_text_and_snapshot` (a fake
  Camofox, SearXNG and page, checking the page text and snapshot in both
  places). The test's own HTTP server keeps the port it picked bound, so it
  can't hand the same port to a director test (two such tests collided
  under load, and the director's serve failed).
- **G2.** `stop_idle` uses `try_lock`, so a server in the middle of a call
  is skipped instead of holding up the loop (AI-off shutdown included). Test:
  in `one_slow_server_does_not_hold_up_another`, `stop_idle` returns under a
  second while the 2 s call runs, and the busy server is kept.
- **G3.** The address row's Copy takes what the row shows
  (`address_text`). The UI test compares them.

**The Claude Code (Haiku) run**, `ai8-logs/haiku-run.sh` as the review left
it, with the director's debug build, the Nix-store SearXNG and Camofox:
exit 0 in 10 s. It connected to `/mcp/claude-code` and listed all nine tools
(`mcp__gimbal__web_search`, `read_page`, `browser_open`, `browser_snapshot`,
`browser_click`, `browser_type`, `browser_scroll`, `browser_back`,
`browser_close`; `gimbal` = connected). Its answer quoted the page:

> **Title:** Flakes - Official NixOS Wiki
> **URL:** https://wiki.nixos.org/wiki/Flakes
> **Sentence from the page:** "Nix flakes are an experimental feature first
> introduced in the 2.4 Nix release … they provide a uniform structure for
> Nix projects, allow for pinning specific versions of each dependency…"

The director's log:

```text
2026-12-13T21:51:42Z event tool app=claude-code tool=web_search answered=searxng ms=673 ok=ok
2026-12-13T21:51:44Z event tool app=claude-code tool=read_page answered=camofox ms=0 ok=error
2026-12-13T21:51:48Z event tool app=claude-code tool=read_page answered=camofox ms=1299 ok=ok
```

The first `read_page` was refused: that SearXNG result's URL was the engine's
redirect wrapper (`http:///go/v1/…`), which `clean_url` rejects as having no
host. Claude Code read the second result (the same wiki page at its direct
address). The revision it sent was the handshake (2024-11-05, answered
2025-11-25), as in r1's recording.

**Correction:** r1's "Not logged in" was an artefact of that run's
environment. With Kyle's normal HOME the CLI is signed in (`claude auth
status` says `loggedIn: true`) and the run above went through; the notes'
r1 section should be read this way.

`scripts/check.sh` after r2: exit 0, "all checks passed".

## r3: steady tests

Kyle chose to fix the flaky tests before the release ("Fix flaky tests
first", then "Just fix it here"); the list is
`gimbal-manager-prompts/AI8-r3-fixes.md`. Built in the review session.

- **The director's test port is kept.** `serve()` now binds and calls
  `serve_on(dir, listener)`; the real `gimbal-ai serve` is unchanged
  (same bind, same "taken by another program" message). The tests bind
  `127.0.0.1:0` and hand that listener over, so no other test can take the
  port in between. The AI-off test holds its port for the whole test: had
  `serve` tried to bind it, it would have answered "taken", so `Ok` means it
  bound nothing.
- **The start wait fails loudly** (10 s; a director that stopped while
  starting panics with its own error) **and waits for the first scan**: the
  control socket is bound before the scan and answers only after it, so a
  plain connect could start a test with no models found
  (`ollamas_size_is_set_on_the_model_and_put_back` failed this way 7 times
  in 20 loaded runs). One `status` call now waits for it.
- **Waits instead of sleeps:** the event listener is waited for by the
  director's receiver count (was 100 ms); "the port is free" after AI is
  turned off is waited for (the HTTP task lets the address go just after
  `serve` returns); the keepalive test loads for 1 s, not 450 ms; the
  slow shared server sleeps 5 s and the quick one must answer while it is
  still running; the mid-load request gets 10 s against a 20 s test load.
  The sleeps that check something does *not* happen ("not yet" at 4
  minutes, nothing loaded on battery, not before a quiet minute) stay.
- **A real fix in Gimbal Manager, found by the search test:** `reveal()`
  scrolls again whenever the page is laid out, for 1.6 s. Opening
  Wallpaper and then Corner roundness from search within that time left
  both re-scrolls live, and the page jumped back to Wallpaper (value 205 =
  Wallpaper's 217 less the 12 px margin; a backtrace at the jump showed
  `reveal`'s idle `scroll_into_view`). Only the newest reveal acts now, and
  the setting marked before it is unmarked. The test waits for the row and
  then checks it stays at the top for 300 ms; that check failed 5 runs in
  10 before the fix and none after.

### Checked

Three more found by the repeated `check.sh` runs, fixed the same way:

- **gimbal-ai `address_guard_refuses_local_ranges_and_allows_public`**
  looked up `example.com` through the real DNS in 2 s, so it needed the
  network. It now checks that `localhost` (the hosts file, no network) is
  refused; `8.8.8.8` still checks a public address with no lookup.
- **gm-ui `the_calibration_dialog_and_its_times`**: the test helper
  `calib_row` waited only until the page's calibration info was non-empty,
  so its second call (on battery) could open the dialog with the first
  call's info. It now waits until the page holds the info just set.
- **gm-system `a_menu_drawn_on_the_dumb_terminal_is_closed`** (M36, not
  AI8) and **a real fix in the sandbox**: a curses menu on the dumb
  terminal is found by its screenful of spaces, and the next ordinary
  output was read as "it closed". Under load the spaces and the menu's
  text (`Help improve?  -> No thanks`) arrive in two reads, so the menu
  itself counted as closed, no key was sent, and the run sat until the
  time limit. Now only output that finishes a line closes it. New test
  `a_menu_drawn_in_two_writes_is_closed` (a 0.3 s pause between the two)
  times out without the fix and passes with it.

### Checked

- `cargo test -p gimbal-ai` 20 times in a row with every CPU busy (24
  busy loops, stopped by PID): **20 of 20 passed** (139 tests, ~5.1 s each).
  Before the start-wait and port fixes, 11 of 20.
- `searching_opens_the_page_at_the_setting` through `scripts/headless.sh`
  10 times, the last 5 with every CPU busy: **10 of 10** (5 of 10 failed
  the new hold check before the `reveal` fix).
- `scripts/check.sh` three times in a row after the last fix: **3 of 3
  passed**, 1,045 tests each; fmt, clippy `-D warnings`, the release
  build and `cargo deny` pass. Every run's `headless.sh:` line says
  private, and `gtk4-broadwayd` was gone afterwards. (The two rounds before
  found the three tests above; each round's failures are fixed here.)
- gimbal-ai's run is ~5.1 s now (was ~3 s): the keepalive test's 1 s load
  and the slow shared server's 5 s.

## Released (Dec 13, 2026)

Kyle: "Release AI8". **0.56.0**: tag `v0.56.0` at `f704e97` (AI8 `bccb508`,
r1 `83c7dc8`, r2 `fbf5b32`, r3 `bc30be3`, version `f704e97`);
`scripts/check.sh` passed on that commit (1,045 tests). gimbal-nix
main=stable=`5df734d` (on AI8's `cac406f` and `f18db0e`; input bump,
CHANGELOG 0.56.0 and "Gimbal OS 126c228." under 0.55.0). Kyle's system
built without switching (`gimbal-manager-0.56.0`). Cache gimbal-cache
`48268bf`, 14 paths, verified.

## What Kyle checks after `gimbal update`

0. `systemctl --user restart gimbal-ai` (or log out and in): the unit has
   no restart trigger, so the running director may still be 0.55.0, which
   has no `/mcp`.
1. AI → Tools: Install SearXNG, then Test (one search).
2. Install Camofox, then Test (opens, reads and closes example.com).
3. Copy the tools address into OpenCode or Claude Code (How to add it),
   and ask it to search for something: the answer cites what it found.
4. Optional: the local-pages switch asks for the administrator's password
   every time.
