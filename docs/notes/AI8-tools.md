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
