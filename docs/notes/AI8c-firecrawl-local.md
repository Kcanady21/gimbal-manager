# AI8c: Firecrawl on this computer, with Camoufox as its browser

Brief: `gimbal-manager-prompts/AI8c-firecrawl-local.md` (Dec 16, 2026), on
0.59.0 (`e50e4ca`) and gimbal-nix `5a70c0d`. Built by Claude, Dec 16, 2026
(Kyle: "build AI8c"). Two repos: gimbal-nix (the stack, the recipe, the
stand-in) and Gimbal Manager (the director and the Tools section).

## What was built

### gimbal-nix

- **`packages/firecrawl/`**
  - `pin.json`: Firecrawl v2.11.967, read by `images.nix` and the weekly
    report.
  - `images.nix`: the API (`ghcr.io/firecrawl/firecrawl` 2.11.967), NuQ
    PostgreSQL (`sha-9b966a6b56c0`), Redis (alpine) and RabbitMQ (3-alpine),
    each pinned by its amd64 digest through `dockerTools.pullImage`, loaded
    into Docker as `gimbal-firecrawl/<name>:<version>-<digest12>`. Gimbal's
    own: the Camoufox stand-in and the gate, built with
    `dockerTools.buildLayeredImage`.
  - `browser/`: `gimbal-firecrawl-browser`, the stand-in for Firecrawl's
    `playwright-service`. `server.mjs` (the `/scrape` + `/health` contract),
    `guard.mjs` (the address table, the same ranges as Gimbal Manager's
    `blocked_ip`), `proxy.mjs` (every request Camoufox makes goes through
    it: absolute-URL http and CONNECT; each host resolved, checked and
    connected to by the checked address). It drives the Nix store's Camoufox
    with Camofox's own `playwright-core` 1.62.1, `camoufox-js` 0.11.5 and
    its `prepareExternalCamoufoxExecutable`, with the options Camofox uses
    (Xvfb virtual display, `humanize`, `os: linux`, no UBO), plus
    `block_webrtc` and Firefox prefs that send loopback through the proxy
    too and turn off DoH and prefetching. Written for Gimbal: no Firecrawl
    code (AGPL-3.0) was copied. Its unit tests (guard, proxy, contract
    against the recorded fixtures) run in its Nix build;
    `test/browser-guard.mjs` runs a real Camoufox against local servers (by
    hand: it needs Xvfb and the browser).
  - `compose.nix`: Gimbal's compose file (decision 3). No published ports;
    `inside` (internal) and `out` networks; every service `cap_drop: ALL` and
    `no-new-privileges`, `pull_policy: never`; API 8 GB, browser 4 GB caps;
    browser and gate read-only roots; no `host.docker.internal`, no
    FoundationDB, no admin routes, no model, no SearXNG.
  - `run.nix`: `gimbal-firecrawl-start` (0600 env file with a fresh
    PostgreSQL password, the 0700 socket folder, `docker load` of any
    missing image, `docker compose up --pull never
    --abort-on-container-exit`) and `gimbal-firecrawl-stop` (`down --volumes`).
- **`recipes/firecrawl.nix`** + its `recipes/index.nix` entry: users join the
  Docker recipe's users; user unit `gimbal-firecrawl.service` gated by
  `ConditionUser` and `%h/.config/gimbal-ai/tools/firecrawl.on`, wanted by
  `default.target`, `Restart=on-failure`, start timeout 300 s.
- **`checks/ai-tools-recipes.nix`**: Firecrawl's facts (unit, marker, users
  in the docker group, no ports, internal networks, never pulls, digests,
  caps, the stand-in's address, the gate as the person, nothing with no
  users) and the stand-in's build.
- **Weekly report**: `checks/os-weekly/behind.py --pins` adds "Pinned tools
  behind their developer's release" (Firecrawl's pin against its newest
  GitHub tag); `run.sh` passes `packages/firecrawl/pin.json`.
- **`flake.nix`**: `packages.firecrawl-browser`, `packages.firecrawl-stack`.

### Gimbal Manager

- **`gimbal-ai`**
  - `tools.rs`: `FIRECRAWL_LOCAL`, `firecrawl_local_ready`, `read_backend`
    reads the new entry; an old `ready.firecrawl.url` moves to
    `firecrawl-local` on load (an entry already there wins).
  - `director/net.rs`: `unix:<path>.sock/rest` goes over the Unix socket
    (`unix-socket` in curl's config); `split_unix`.
  - `director/mcp.rs`: `firecrawl_local_read` (Gimbal's own gets no key, an
    own Firecrawl only its own key; the final address is checked);
    `firecrawl_scrape` asks for `onlyMainContent`, reads `metadata.url`,
    turns Firecrawl's page failures into plain words (refused, moved,
    the site's error, `SCRAPE_ALL_ENGINES_FAILED`, `SCRAPE_TIMEOUT`, not
    running); `read_routed` sends local pages to Camofox when the
    administrator's switch is on; the `firecrawl-local` state row; separate
    tests for `firecrawl` and `firecrawl-local`.
  - `dirs.rs`: `firecrawl_marker`, `firecrawl_dir`, `firecrawl_socket`.
- **`gm-ui/src/ai_tools.rs`**: the Firecrawl row under On this computer
  (Install / Use my own… / Test / Remove), offered at 30 GiB of total memory
  and up; the plain line below that; Install's question (Docker, and
  replacing an own Firecrawl); Remove (stop the unit, remove its images
  while Docker still runs, delete its settings, then the recipe); Use my own
  Firecrawl… (address + optional key in the keyring, then Test); the default
  page reader's "Firecrawl (this computer)" / "Firecrawl (your own)";
  `sync_units` knows `gimbal-firecrawl.service`.
- **`docs/director.md`**: **Firecrawl on this computer (AI8c)**, and the
  Tools section's lines updated.

## Step 0's answers

1. **Version and images** (Dec 16, 2026). Newest tag `v2.11.967` (commit
   `b0d7f17`). The API image has that version tag; `nuq-postgres` and
   `playwright-service` only have `sha-…` tags for commits that changed them
   (and `latest`): the last `apps/nuq-postgres` change at the tag is
   `9b966a6b56c0`, which has an image. Digests (amd64):
   - API `sha256:d57e08e162dabad53fedb2a86dd1ddedb8fee488f2b52dddfb30fffe1df77f67`
     (index `5719120e…`), 269 MB download, 800 MB as a store tarball;
   - NuQ PostgreSQL `sha256:49ec6829172d8ec2c63140815d04a56a7e75fe87637d72375221845c03c07ddb`,
     168 MB / 459 MB;
   - Redis alpine `sha256:784c64a831a6…`, 45 MB / 130 MB;
   - RabbitMQ 3-alpine `sha256:85908ad0de1d…`, 72 MB / 136 MB (3-management
     is 114 MB and adds a web page Gimbal doesn't use);
   - Gimbal's stand-in 1.3 GB (gzip; Camofox's whole closure, Node, Xvfb,
     Mesa) and gate 18 MB.

   `dockerTools.pullImage` fetches each, and `docker load` takes them.
2. **Firecrawl's own stack once, unchanged** (its compose file with images by
   digest, the API published on 127.0.0.1 only): liveness 11 s after `up`;
   `POST /v2/scrape` answers `{success, data: {markdown, metadata: {url,
   sourceURL, statusCode, title, proxyUsed, …}}}`; `url` is the final
   address, `sourceURL` the one asked. The stock `playwright-service`'s
   answers are the fixtures in `packages/firecrawl/browser/fixtures/`:
   normal, redirect, 404 (`pageError: "Not Found"`), private, loopback, and
   a public name resolving to 127.0.0.1 (`localtest.me`) all refused as
   `{content: "", pageStatusCode: 403, pageError: "Blocked insecure target
   URL …: resolves to a private/internal address"}`. Public redirect
   services (httpbin.org, httpbingo.org, httpbun.com) refuse to redirect to
   private addresses themselves, so the redirect case is tested locally.
   Memory, stock: 1.35 GB idle at 10 minutes (API 843 MB, RabbitMQ 168 MB,
   browser 234 MB, PostgreSQL 93 MB, Redis 7 MB).
3. **The stand-in.** Camofox launches Camoufox with `camoufox-js`'s
   `launchOptions` and an Xvfb virtual display found with `which` (so the
   image needs `which`, `xkbcomp` and `/bin/sh`: Xvfb compiles its keymap
   through the shell). It answers the contract exactly (same keys, same
   refusal shape) and, through Firecrawl, `/v2/scrape` reads pages. The
   guard, in a real Camoufox (`test/browser-guard.mjs`, with 127.0.0.1 as
   "the internet" and 127.0.0.2 as "the home network"): the page read; no
   image, `fetch` or websocket reached the private server; a redirect to a
   private address was refused (403 with the proxy's mark); a loopback
   address didn't skip the proxy; https to a private address failed with
   `NS_ERROR_PROXY_FORBIDDEN`; a name that doesn't resolve is
   `NS_ERROR_PROXY_BAD_GATEWAY`, an ordinary failure (7/7). Through the
   real stack: `192.168.1.1`, `127.0.0.1:13300`, `[::1]`, `localtest.me`
   refused.
4. **The gate.** The socat container, as uid 1000 with the socket folder
   bind-mounted from `$XDG_RUNTIME_DIR`, makes `api.sock` mode `srw-------`
   owned by the person; `curl --unix-socket` reaches the API through it. The
   fallback (a keyed port) wasn't needed.
5. **Gimbal's compose file.** API and stand-in reach the internet; Redis,
   RabbitMQ and PostgreSQL don't (`wget http://1.1.1.1` fails in each); the
   gate has no shell at all. `docker ps` shows no published port. With
   every capability dropped, Redis runs; RabbitMQ needs `SETUID`, `SETGID`
   (its entrypoint's `su-exec`) and `DAC_OVERRIDE` (its health check, run as
   root, reads the rabbitmq user's cookie); PostgreSQL needs `SETUID`,
   `SETGID`, `CHOWN`, `FOWNER` and `DAC_OVERRIDE` (it makes and owns its
   data folder, then can't read it without the last). The API, stand-in and
   gate run with none.
   Memory, Gimbal's stack: 1.58 GB idle at 5 minutes (API 853 MB, stand-in
   485 MB, RabbitMQ 139 MB, PostgreSQL 92 MB, Redis 7 MB, gate 1 MB),
   1.70 GB while reading a long page. The row says "about 2 GB". First start
   from nothing (loading the images from the store): 61 s to the socket;
   later starts about 35 s.
6. **Camoufox vs Chromium** (below).
7. **A VM check: not built.** A NixOS VM test has no internet, and the guard
   refuses the VM's own private addresses by design, so a VM can't read a
   page without a test-only way around the guard, which Gimbal shouldn't
   ship. So the weekly report only lists the pin against Firecrawl's newest
   tag ("Pinned tools behind their developer's release"), and moving it is a
   gimbal-nix change by hand (`pin.json`'s `how` says what to change).

### Camoufox vs Chromium (for Kyle's question)

Ten public pages picked ahead of time, read the same afternoon from this
desktop. "Firecrawl + Chromium" is Firecrawl's own stack, "Firecrawl +
Camoufox" is Gimbal's, "Camofox" is Camofox on its own (open, read the
page's text). Characters are the text that came back.

| Page | Kind | Firecrawl + Chromium | Firecrawl + Camoufox | Camofox |
| --- | --- | --- | --- | --- |
| example.com | plain | read, 958 chars, 0.4 s | read, 958, 0.7 s | read, 917, 0.7 s |
| en.wikipedia.org/wiki/Firefox | plain | read, 348,766, 1.4 s | read, 420,651, 1.3 s | read, 129,851, 0.7 s |
| gnu.org/licenses/gpl-3.0.html | plain | failed (timed out, 31 s) | failed (timed out, 60 s) | read, 37,386, 0.5 s |
| github.com/firecrawl/firecrawl | scripts | read, 23,701, 1.6 s | read, 23,701, 1.7 s | read, 15,917, 0.8 s |
| react.dev | scripts | read, 12,119, 0.9 s | read, 12,119, 0.8 s | read, 6,657, 0.8 s |
| reddit.com/r/NixOS | scripts | **blocked** (260 chars, "blocked") | **read**, 10,420, 2.1 s | empty page (title only) |
| nowsecure.nl | bot check | 74 chars (its check page) | 74 chars | 43 chars |
| g2.com (Firecrawl's reviews) | bot check | **refused** (403) | **refused** (403) | **refused** (nothing) |
| zillow.com | bot check | **refused** (403, "press & hold") | **read**, 1,558, 1.7 s | read, 2,359, 0.7 s |
| etsy.com | bot check | **refused** (403) | **read**, 1,719, 1.0 s | read, 1,838, 0.8 s |

- Camoufox under Firecrawl read three of the four sites that refused
  Chromium (Reddit, Zillow, Etsy). G2 refused all three. nowsecure.nl gave a
  short check page to all three: none got past it, and none tried to solve
  anything.
- gnu.org isn't a Firecrawl problem: its IPv4 address doesn't answer from
  this network (this computer reaches it over IPv6), and Docker's networks
  here are IPv4 only. Camofox runs on the host, so it used IPv6.
- Firecrawl's text is cleaner and longer where both read (Wikipedia's whole
  article and its references as Markdown; Camofox's `innerText` drops
  links). Reddit through Camofox came back empty because its text was read
  before the page's scripts filled it in.

## Live checks

All with scratch folders under the session's scratchpad (`XDG_CONFIG_HOME`,
`XDG_RUNTIME_DIR`, `XDG_STATE_HOME`, …), never Kyle's `~/.config/gimbal-ai`,
his keyring or his director on 13300.

- **The stack from the build** (`nix build .#firecrawl-stack`,
  `gimbal-firecrawl-start` with scratch folders): socket 0600, no published
  port, networks as above.
- **A scratch director** (`target/release/gimbal-ai serve --port 13420`, a
  scratch `tools.json` whose `firecrawl-local.url` is the scratch socket, a
  `secret-tool` that always fails): `tools/list` on `/mcp/opencode` offers
  `read_page` ("Reads a web page with Firecrawl on this computer.");
  Wikipedia (420,651 characters, 1.4 s), react.dev (0.9 s) and r/NixOS
  (2.2 s) read; log lines `tool app=opencode tool=read_page
  answered=firecrawl-local ms=1417 ok=ok`. `192.168.1.1` and `localtest.me`
  were refused by the director's own guard before reaching Firecrawl. With
  a scratch `ai-tools.json` `{"local_pages": true}` and no Camofox:
  "Firecrawl on this computer can't open pages on this computer or your home
  network. Camofox can: …". The socket's `tools` row: `{id:
  "firecrawl-local", set_up: true, running: true, own: false, address:
  null, backs: ["read_page"]}`, `default_read: "firecrawl-local"`;
  `tools.test {id: "firecrawl-local"}` → "Read https://example.com: Example
  Domain" (367 ms).
- **Found and fixed live:**
  - a name that doesn't resolve was reported as "refused" by the stand-in
    (any proxy error matched); now only `NS_ERROR_PROXY_FORBIDDEN` is a
    refusal (and a browser-guard check says so);
  - an unreadable page came back as Firecrawl's HTTP 500
    `SCRAPE_ALL_ENGINES_FAILED`, which the director would have called "isn't
    working right now"; now "… couldn't read that page: the address may be
    wrong, or the site didn't answer." (and `SCRAPE_TIMEOUT` likewise);
  - Xvfb wouldn't start in the container (no `which`, no `/bin/sh` for its
    keymap compiler); added both and `xkbcomp`;
  - PostgreSQL's and RabbitMQ's images declare volumes, so each stop left
    unnamed volumes behind; the stop script now uses `down --volumes`
    (checked: after a start, a read and a stop, no container, network,
    volume or socket of the stack is left).
- **Real agent runs:**
  - **OpenCode 2.5.0** (`run --standalone`, scratch XDG folders with a copy
    of OpenCode's data for its Ollama Cloud sign-in, deleted afterwards; a
    scratch `OPENCODE_CONFIG` whose only MCP entry is
    `http://127.0.0.1:13420/mcp/opencode`; model
    `ollama-cloud/deepseek-v4.1-flash`, the `:1214` tag is no longer
    listed): found `gimbal.read_page`, read `https://react.dev/` and
    summarized it in two sentences. Log: `tool app=opencode tool=read_page
    answered=firecrawl-local ms=1107 ok=ok`.
  - **Claude Code 2.1.337** (`-p --model haiku`, scratch `--mcp-config`
    with only `http://127.0.0.1:13420/mcp/claude-code`,
    `--strict-mcp-config`, `--allowedTools mcp__gimbal__read_page`): read
    r/NixOS and described the feed. Log: `tool app=claude-code
    tool=read_page answered=firecrawl-local ms=1938 ok=ok`.
- **Afterwards:** the scratch director and stack stopped by PID / the stop
  script; every image pulled or loaded for this (the five step-0 images by
  digest, every `gimbal-firecrawl/*` tag) removed; the 15 unnamed volumes
  the runs left (created 13:51–14:25, before the `--volumes` fix) removed;
  Kyle's two older volumes untouched. Nothing listens on 13396–13399, 13420
  or 13303.

## Screenshots

On a private headless Mango (a scratch copy of `headless.sh` whose Mango
config leaves out `drag_tile_small`, which this Mango build doesn't know;
the fixture itself wasn't changed), from a temporary test that was removed
before committing.

![Offered at 64 GB](ai8c-shots/01-offered.png)
![Install's question](ai8c-shots/02-install-question.png)
![Installed](ai8c-shots/03-installed.png)
![Under 32 GB](ai8c-shots/04-under-32-gb.png)
![Use my own Firecrawl](ai8c-shots/05-use-my-own.png)

## Decisions made while building

- **30 GiB, not 32.** A "32 GB" computer reports a little under 32 GiB
  (firmware and graphics take some), so the row's line is 30 GiB of
  `MemTotal`; the words still say 32 GB.
- **Images by digest in Nix, by tag in Docker.** `docker load` drops an
  image's registry digest, so the compose file names the loaded image
  `gimbal-firecrawl/<name>:<version>-<digest12>`; the digest is pinned in
  `images.nix` and the tag can't be anything else.
- **RabbitMQ 3-alpine** instead of Firecrawl's 3-management (no web page;
  smaller). Its health check works the same.
- **The stand-in keeps Camoufox's own user agent** and ignores Firecrawl's
  `user-agent` header (a different one would give the fingerprint away);
  cookies and other headers are passed like Firecrawl's service does.
- **Online Firecrawl** now also asks for `onlyMainContent` and takes the
  final address from `metadata.url`; its row always backs both tools
  (it only ever has a key now).
- **Docker's group needs a new sign-in.** A user service runs with the
  groups the person signed in with, so after installing (when the person
  wasn't in the docker group), Gimbal Manager says to sign out and back in
  once; until then the unit fails and retries.

## Still open (for Kyle's hand test, and later)

- The real install through gimbald and the Store (a rebuild), signing out
  and in, the unit starting with AI on, Test, and an agent reading a page
  through Kyle's real director; Remove afterwards (images and settings gone,
  Docker kept if he set it up himself).
- **The API container can reach the host through Docker's gateway** (a
  service on this computer listening on every address). The API only
  fetches what it's asked, its own `safeFetch` refuses private addresses,
  and the director checks the model's address first; the browser can't.
  A firewall rule for Docker's bridge would close it; not done here.
- **IPv6**: sites this network reaches only over IPv6 fail in Firecrawl
  (gnu.org). Docker's `out` network could get IPv6 later.
- The stand-in image is 1.3 GB because it takes Camofox's whole package; a
  slimmer package with only what the stand-in imports would cut it.

## Tests

- **gimbal-nix:** the stand-in's 9 unit tests in its build; `nix build
  .#checks.x86_64-linux.ai-tools-recipes` (Firecrawl's facts) passes;
  `checks/apps.sh` (every app and recipe, the whole system with all of them)
  exits 0; `behind.py --pins packages/firecrawl/pin.json` prints the pinned
  section ("up to date").
- **Gimbal Manager:** new `gimbal-ai` tests — `split_unix`, a request over a
  Unix socket, the new entry and the move off online Firecrawl, Gimbal's
  own read over its socket with no key, an own Firecrawl with only its own
  key, the failure words (moved, refused, a site's 404, all engines failed,
  timed out, not running), local pages to Camofox, the state row. New UI
  tests (private display): offered at 64 and 31 GiB, the line at 16 GiB;
  install and remove; Install with Docker already set up; Use my own
  Firecrawl with a key, then Remove.

## The checks

- **`scripts/check.sh`**: exit 0, "all checks passed": fmt, clippy
  `-D warnings`, the tests on a private display (`headless.sh: private
  headless Mango (pid 234360, /run/user/1000/wayland-1)`, no
  `gtk4-broadwayd` afterwards), the release build and `cargo deny check`.
  1,137 passed, 0 failed, 1 ignored under `RUST_TEST_THREADS=8`.

## Released (Dec 16, 2026)

Kyle: "Release AI8c". Released as Gimbal Manager 0.60.0: tag `v0.60.0` at
`5b29fe7` (AI8c `e717661`, version bump `5b29fe7`); `scripts/check.sh`
passed on the tag (1,137 passed, 0 failed, 1 ignored, private headless
Mango). gimbal-nix main = stable = `5d135ea` (Part A `2b92ac3`, input bump
and What's new). Kyle's system built with it (not switched). Package cache
gimbal-cache `5104ce9` (14 paths, verified).

After `gimbal update`: restart the director (`systemctl --user restart
gimbal-ai`), as after AI8 and AI8b. Then, to try it: AI & Agents → Tools →
Firecrawl → Install (a rebuild; if you weren't in the docker group, sign out
and back in once), Test, and an agent's `read_page`. "Still open" above is
the hand-test list.
