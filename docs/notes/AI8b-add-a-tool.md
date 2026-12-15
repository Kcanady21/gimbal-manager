# AI8b: Add a tool… (the MCP Registry, pasted tools, pinned, in the sandbox)

Brief: `gimbal-manager-prompts/AI8b-add-a-tool.md` (Dec 15, 2026), on
0.58.0 (`3fe90f7`, after the 0.58.0 notes). Built Dec 15, 2026.

## What was built

- **gimbal-ai library**
  - `tools.rs`: `tools.json` schema 2 (`added`), `Grants` / `Added`, clean
    ids, schema 1 loads as schema 2 with `added: []`, `is_local_address`
    (settings pointing at this computer, home network or Tailscale).
  - `secrets.rs`: AI-D23's secrets list (`~/.ssh`, `~/.gnupg`, keyrings,
    browser profiles, `~/.config/gh`, `~/.claude`, `~/.claude.json`,
    OpenCode/Hermes data, Gimbal AI's config and data).
  - `tools/plan.rs`: `ToolPlan`, `PlanSetting`, `OtherWay`, value templates,
    `apply_values` / `apply_values_keyed`, secret-word guessing, local
    setting notes.
  - `tools/registry.rs`: MCP Registry v0.1 search/entry parsing and fetch
    (`net.rs`, `GIMBAL_AI_REGISTRY_URL` override), decision 9's order and
    active-only filter, settings from `environmentVariables`, named and
    positional `packageArguments`, `runtimeArguments`, `format: filepath`,
    Docker option filtering, `mcpb`/`nuget`/`sse`/local-HTTP reasons.
  - `tools/paste.rs`: `npx`, `uvx`, `docker run`, program paths, addresses,
    Claude Desktop `mcpServers`, VS Code `servers`, single
    `{"command","args","env"}`, and the unreadable message.
  - `tools/install.rs`: pinned npm (`--save-exact`, own bin, `package-lock`
    integrity), PyPI (`uv venv` + `uv pip install`, hashes from PyPI), Docker
    (`docker pull` + digest), program/url; streamed output with the last 50
    lines; failed installs delete the folder; `pin.json` / `pin` string;
    version resolution through npm/PyPI/Docker metadata.
  - `tools/sandbox.rs`: pure argv for bubblewrap + pasta, route policy table,
    generated resolv.conf (192.0.2.3), secrets covers, grants, desktop
    Wayland socket only, Docker's own command line, unsandboxed check, blocked
    text detection.
- **gimbal-ai director**
  - `director/added.rs`: `tools.registry`, `tools.plan`, `tools.add`,
    `tools.update.check`, `tools.update`, `tools.change`, `tools.remove`,
    jobs with progress/done/failed events, sign-in probe, logs.
  - `director/mcp_client.rs`: starts added tools through the sandbox/Docker
    or unsandboxed by id+pin, resolves keyring env/header templates, added
    tool cache, Test, decision 5a blocked text handling.
  - `director/mcp.rs`: added tools in the tools address as `<id>_<tool>`,
    per-app switches, tools state rows, `blocked=local` on `tool` lines.
  - `director/control.rs`: the new socket methods (protocol v1).
  - `director/mod.rs`: `GIMBAL_AI_TOOLS_FILE` test override for the root
    ai-tools path (so live checks never touch `/etc/gimbal/ai-tools.json`).
- **gimbald / gm-system / policy**
  - `SetAiUnsandboxed(id, pin, on)` and polkit
    `io.github.kcanady21.gimbal.ai-unsandboxed-tool` (`auth_admin`, every
    time). `/etc/gimbal/ai-tools.json` now keeps both `local_pages` and
    `unsandboxed: [{id, pin}]`, mode 0644.
  - gm-system `set_ai_unsandboxed`.
- **gm-ui Tools section**
  - Added tools group with each row's name, version, how it runs, sandbox
    state, last error, Test, Settings and access…, Check for a newer
    version, Remove.
  - Add a tool… dialog: Registry search with More, Paste, the plan page
    (vouches, command box, settings with folder chooser/keyring tick/local
    note, grants, what Gimbal leaves out, other ways, the always-shown
    sandbox line), Add/Update progress and Test, Settings and access… with
    Run without the sandbox and its warning, Remove dialog.
  - `any_tool_set_up` includes added tools so the director runs for them.
- **Nix**
  - `nix/gimbal-ai.nix`: the unit gets bubblewrap, passt, iproute2, bash,
    Node.js LTS, uv and Python 3 by store path, and
    `UV_PYTHON_DOWNLOADS=never`. `flake.nix` sets the same build-time
    defaults.
- **Docs/tests**: `docs/director.md` → **Added tools (AI8b)**; fixtures for
  Registry entries, pasted forms, blocked client errors; sandbox tests that
  run; gimbald policy/file tests; UI tests.

## Step 0 answers

### 1. The Registry

Current schema is
`https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json`.
Fixtures captured from the live Registry (Dec 15, 2026) are in
`crates/gimbal-ai/tests/fixtures/registry/`.

- **Input / InputWithVariables:** `isRequired`, `isSecret`, `default`,
  `choices`, `format` (`string`, `number`, `boolean`, `filepath`), `value`
  (fixed; `{name}` placeholders replaced from `variables`), `placeholder`,
  `description`, and `variables` (a map of `Input`s).
- **Arguments:** `packageArguments` are `positional` (`valueHint`, `value`,
  `isRepeated`) or `named` (`name` flag, `value`, `isRepeated`), both with
  the `Input` fields above; `runtimeArguments` are arguments to the runtime
  (`npx`, `uvx`, `docker`); `runtimeHint` names it.
- **Package transport:** `stdio`, or `streamable-http` with a local URL
  template (and headers); `sse` is the older transport. Remote transports
  are `streamable-http` / `sse` with a URL, `headers` (`KeyValueInput`s) and
  `variables` for URL placeholders.
- The search answer is `{servers: [{server, _meta}], metadata:
  {nextCursor, count}}`; a single entry is
  `GET /v0.1/servers/<urlencoded name>/versions/latest` →
  `{server, _meta}`. Status is `_meta["io.modelcontextprotocol.registry/official"].status`.
- Fixture entries: npm (`server-everything`), PyPI (`api-everything` and
  `mcp-server-time`), OCI (`mcp-dockerfile-lint`), remote with a secret
  header (`ai.realtimeapi/mcp`), `mcpb` (only, and an entry with a remote),
  non-active (`deprecated`), both a package and a remote
  (`com.formatho/runtime`), local-HTTP package (`mcp-abap-adt-compact-http`),
  and the search page with a cursor.

### 2. The sandbox network on this desktop

Kyle's `/etc/resolv.conf` is:

```text
search bicolor-armadillo.ts.net lan
nameserver 100.100.100.100
nameserver fd7a:115c:a1e0::53
options edns0
```

Both nameservers are inside the blocked 100.64/10 and fc00::/7 ranges.

Exact command lines that were built and used:

```text
pasta -q --config-net --no-map-gw -T none -U none --dns-forward 192.0.2.3 -- \
  bash -c 'set -e
    ip route add unreachable 10.0.0.0/8
    ip route add unreachable 172.16.0.0/12
    ip route add unreachable 192.168.0.0/16
    ip route add unreachable 100.64.0.0/10
    ip route add unreachable 169.254.0.0/16
    ip -6 route add unreachable fc00::/7
    ip route add table 4242 unreachable 10.0.0.0/8
    ip route add table 4242 unreachable 172.16.0.0/12
    ip route add table 4242 unreachable 192.168.0.0/16
    ip route add table 4242 unreachable 100.64.0.0/10
    ip route add table 4242 unreachable 169.254.0.0/16
    ip -6 route add table 4242 unreachable fc00::/7
    ip rule add priority 4242 to 10.0.0.0/8 lookup 4242
    ip rule add priority 4242 to 172.16.0.0/12 lookup 4242
    ip rule add priority 4242 to 192.168.0.0/16 lookup 4242
    ip rule add priority 4242 to 100.64.0.0/10 lookup 4242
    ip rule add priority 4242 to 169.254.0.0/16 lookup 4242
    ip -6 rule add priority 4242 to fc00::/7 lookup 4242
    exec bwrap --die-with-parent --new-session --unshare-all --share-net --cap-drop ALL \
      --ro-bind /nix /nix --ro-bind /run/current-system /run/current-system \
      --proc /proc --dev /dev --tmpfs /tmp \
      --ro-bind /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt \
      --ro-bind /etc/hosts /etc/hosts --ro-bind /etc/passwd /etc/passwd \
      --ro-bind /etc/group /etc/group --ro-bind /etc/nsswitch.conf /etc/nsswitch.conf \
      --ro-bind /tmp/.../generated.resolv.conf /etc/resolv.conf \
      --ro-bind /nix/store/...-nix-ld/bin/nix-ld /lib64/ld-linux-x86-64.so.2 \
      --ro-bind /nix/store/...-bash/bin/bash /bin/sh \
      --ro-bind /nix/store/...-coreutils/bin/env /usr/bin/env \
      ... grants ... covers ... --bind TOOL_DIR TOOL_DIR --chdir TOOL_DIR PROGRAM ...'
```

The generated `/etc/resolv.conf` is `nameserver 192.0.2.3` plus
`options edns0`. `192.0.2.3` (documentation range) is used rather than
`10.0.2.3` because 10/8 must be unreachable; pasta intercepts the forward
address. The policy table 4242 + `ip rule` are needed because Kyle's desktop
has a connected 192.168.1.0/24 (and a ULA /64) that is more specific than
the /16 and fc00::/7 main-table unreachable routes. The environment is
passed through the director's `Command::env_clear()` and only the allowed
variables (so no secret is ever in argv); bwrap inherits that cleared
environment. `--no-map-gw` stops gateway/loopback mapping; `-T none -U none`
stops inbound forwards.

Results from inside (with `pasta` + `bwrap`):

- **MagicDNS:** `registry.modelcontextprotocol.io` resolved
  (`34.61.200.254`, A; AAAA too for `google.com`) through pasta's forward to
  the host resolver; `us-lax-wg-402.mullvad.ts.net` resolved to
  `100.75.147.32`; HTTPS to the Registry returned 200. The query went to
  `100.100.100.100` in the host's namespace over pasta, never a direct route
  inside the sandbox.
- **Tailnet connection:** `us-lax-wg-402.mullvad.ts.net:80` failed at once
  with `OSError: [Errno 113] No route to host` (route unreachable), not a
  timeout.
- **Scratch server on 127.0.0.1:13591:** refused / unreachable inside
  (`ECONNREFUSED`/`[Errno 111]`), because there is no host-loopback mapping.
- **192.168.1.1:80:** failed at once (`EHOSTUNREACH` / `No route to host`),
  including the connected /24 conflict handled by the policy rules.
- **Director 13300:** `Connection refused` (the namespace's own loopback).
- **Router resolver:** with `--dns-host 192.168.1.1` (a scratch host-resolver
  setting) the same generated resolv file resolved the Registry and HTTPS
  returned 200.
- **Loopback resolver and resolver in a blocked range:** a scratch DNS
  server inside `unshare -Urn` on `127.0.0.53:53` and one on
  `100.64.0.1:53` both answered a query sent to the generated file's
  `192.0.2.3` through pasta's `--dns-forward` (answer `203.0.113.7`); the
  integration test covers the 100.64/10 case with `unshare -Urn`, and skips
  with a line if user namespaces aren't available.
- **With the local-network grant:** the sandbox uses the host's plain shared
  network (bubblewrap alone, no pasta) and a scratch server on 127.0.0.1 is
  reachable (tests verify both blocked and reachable).

**Blocked client text** (`crates/gimbal-ai/tests/fixtures/blocked/`):

| Client | 127.0.0.1:13591 | 192.168.1.1:80 |
| --- | --- | --- |
| Node `fetch` | `TypeError: fetch failed` / `ECONNREFUSED connect ECONNREFUSED 127.0.0.1:13591` | `EHOSTUNREACH connect EHOSTUNREACH 192.168.1.1:80 - Local (0.0.0.0:0)` |
| Python `requests` | `ConnectionError: HTTPConnectionPool(host='127.0.0.1', port=13591)… Connection refused` | `ConnectionError: … [Errno 113] No route to host` |
| Python `httpx` | `ConnectError: [Errno 111] Connection refused` | `ConnectError: [Errno 113] No route to host` |
| Python `aiohttp` | `ClientConnectorError: Cannot connect to host 127.0.0.1:13591 … [Connect call failed ('127.0.0.1', 13591)]` | `ClientConnectorError: … [No route to host]` |

Go wasn't installed and the Registry tools chosen weren't Go tools, so no Go
program was tested. `looks_blocked` spots all these texts (including
`EHOSTUNREACH`); `names_address` decides "was blocked" vs "may have been".

### 3. Packages in the sandbox, for real

Through the scratch director (port 13420, all XDG dirs and HOME under
`/tmp/gimbal-live`, a fake `secret-tool`, scratch `ai-tools.json`):

- **PyPI `mcp-server-time` 2026.12.5** (`io.github.modelcontextprotocol/server-time`)
  — plan command `~/.local/share/gimbal-ai/tools/server-time/.venv/bin/mcp-server-time`;
  installed 31 packages in 0.6 s; pin
  `2026.12.5:cc3917933cd788be`, PyPI hashes for
  `mcp_server_time-2026.12.5-py3-none-any.whl` and `.tar.gz`; 3 tools
  (`get_current_time`, `convert_time`, `get_time_ago`); call
  `get_current_time {timezone: UTC}` returned
  `2026-12-15T16:19:40+00:00` Tuesday. **nix-ld** loaded
  `pydantic_core` and `cryptography`; no additional library beyond nix-ld's
  set was needed.
- **npm `@modelcontextprotocol/server-filesystem` 2.4.3**
  (`io.github.modelcontextprotocol/server-filesystem`) — folder
  `/tmp/gimbal-live/notes` granted read-write; pin
  `2.4.3:0de95e3719353daa`, `npm_integrity`
  `sha512-g+5xMPY87CCmzLOiWkv5bL9P7cNLGrO51NErCtEGge7R4tsTqOlIWYUcYXV1SxfDdYpTLtqL2+SiWdrZXHlkVQ==`;
  16 tools; `read_text_file` read the granted `a.txt` ("hello from notes\n")
  and refused `/etc/hostname` with "Access denied - path outside allowed
  directories".
- **Docker `ghcr.io/basitalisandhu/mcp-dockerfile-lint:0.3.0`**
  (`io.github.basitalisandhu/mcp-dockerfile-lint`) — pulled once, digest
  `ghcr.io/basitalisandhu/mcp-dockerfile-lint@sha256:fa92c76b4a2e159e0231f23ffc508ebadea86f244a09b689c6c09f14d04629f4`,
  pin `0.3.0:f722773663f219b1`; 3 tools; `lint_dockerfile` on an inline
  Dockerfile returned findings (17 ms), log `tool … answered=mcp-dockerfile-lint ok=ok`.

### 4. Local-HTTP package

A package with a local `streamable-http` transport (e.g.
`io.github.fr0ster/mcp-abap-adt-compact-http`, localhost:PORT template) is
not offered: its plan is blocked with "This tool runs as a small web server,
which Gimbal doesn't run yet." (decision 4's allowed fallback; no port
forwarding is implemented).

### 5. Pasted forms

Fixtures in `crates/gimbal-ai/tests/fixtures/paste/`: `npx -y pkg`,
`npx pkg@1.2.3 --flag`, `uvx pkg`, `uvx --from pkg cmd`,
`docker run -i --rm -e X=1 --privileged --network host -v /:/host --device
/dev/null -v /var/run/docker.sock:/var/run/docker.sock ghcr.io/example/tool:1.0 --flag`,
`/opt/tools/server --stdio`, `https://example.com/mcp`, Claude Desktop
`{"mcpServers": …}`, VS Code `{"servers": …}`, and a single
`{"command","args","env"}`. Docker options are never passed and are listed
under "What Gimbal leaves out".

## Live checks

All under `/tmp/gimbal-live`, with the build's director on 13420, a fake
`secret-tool`, scratch XDG/HOME/data/cache and scratch `ai-tools.json`.
Kyle's director on 13300 was never touched. (The live runs used the build
just before the final id cleanup; the final `clean_id` maps hyphens to
underscores, e.g. `server_time`.)

- **Plans/installs/pins/calls** for the three real tools above, via the
  socket and `/mcp/opencode`.
- **MagicDNS/blocked/grants:** a pasted program tool resolved
  `registry.modelcontextprotocol.io` (`34.61.200.254`) and
  `us-lax-wg-402.mullvad.ts.net` (`100.75.147.32`) inside the sandbox; its
  fetch to `http://127.0.0.1:13591/` returned `isError: true` with
  `URLError: … Connection refused` plus "This tool may have been blocked
  from reaching a program on this computer or the home network. The person
  can allow it in Settings → AI & Agents → Tools.", the row's error was
  "Blocked from reaching this computer or your home network", and the log
  line had `blocked=local`. After `tools.change` with `local_network: true`
  the same call returned `OK 200 hi` and the row error cleared.
- **Pasted address:** `https://time.b77.ai/mcp` planned as blocked
  (`sign_in`: 401 with `resource_metadata`); `https://mcp.realtimeapi.ai/mcp`
  planned, added with its optional `X-API-Key` left out, and offered 6
  tools. (An unauthenticated fetch on `mcp.formatho.com` was refused by
  Cloudflare, so it was removed.)
- **Pasted command:** the program tool above was added from
  `/tmp/gimbal-live/blocked_tool.py` with its own `pin.json` and folder.
- **Run without the sandbox:** with a scratch `/tmp/gimbal-live/ai-tools.json`
  containing `{"local_pages":false,"unsandboxed":[{"id":"blocked_tool_py","pin":"local:27d0f37600fd113e"}]}`,
  `tools.change` with `local_network: false` then the fetch call ran outside
  the sandbox and reached the host's 127.0.0.1 server (`OK 200 hi`); the
  `tools` row said `sandboxed: false`. The real polkit password prompt is
  Kyle's to try.
- **Real agent runs:**
  - **OpenCode 2.4.4** (`--standalone`, scratch copied OpenCode data/auth,
    scratch `OPENCODE_CONFIG` whose only MCP entry was
    `http://127.0.0.1:13420/mcp/opencode`, model
    `ollama-cloud/deepseek-v4.1-flash:1214`): called
    `gimbal.server_time_get_current_time {timezone:"UTC"}` → got
    `{"datetime":"2026-12-15T16:22:41+00:00","day_of_week":"Tuesday",…}`
    and answered `2026-12-15T16:22:41+00:00, Tuesday`. Director log:
    `tool app=opencode tool=server_time_get_current_time answered=server-time ms=2 ok=ok`.
  - **Claude Code 2.1.345** (`--model haiku`, scratch `--mcp-config` with
    only `http://127.0.0.1:13420/mcp/claude-code`, `--strict-mcp-config`,
    Kyle's normal HOME for its sign-in): saw all 30 tools (`gimbal`
    connected), called `mcp__gimbal__server_time_get_current_time`, and
    answered `2026-12-15T16:22:48+00:00, Tuesday`. Director log:
    `tool app=claude-code tool=server_time_get_current_time answered=server-time ms=2 ok=ok`.
- **Screenshots** (`docs/notes/ai8b-shots/`, on a private headless Mango
  with the fake source and director): added rows, Registry search, plan,
  Paste. See below.

![Added rows](ai8b-shots/01-added-rows.png)
![Registry search](ai8b-shots/02-search.png)
![Plan](ai8b-shots/03-plan.png)
![Paste](ai8b-shots/04-paste.png)

## Decisions made while building

- DNS forward address is `192.0.2.3` (documentation range) rather than
  10.0.2.3, because 10/8 is blocked; policy table 4242 handles connected
  home/ULA routes. Both are documented in `docs/director.md`.
- The environment is cleared on the spawned process (`Command::env_clear`)
  instead of bwrap `--clearenv`/`--setenv`, so secrets stay out of argv.
- A keyring value for an optional secret that has no value is left out
  rather than making the tool fail for a missing key; the UI can untick
  "Keep in the keyring" to store a value plainly.
- Local-HTTP packages are refused with the brief's allowed message; sign-in,
  `mcpb`, NuGet, `sse` and automatic updates are out of scope as the brief
  says.
- `GIMBAL_AI_TOOLS_FILE` (or `GIMBAL_AI_TOOLS`) lets tests and the live
  check point at a scratch ai-tools file; the real default remains
  `/etc/gimbal/ai-tools.json`.
- `clean_id` uses AI8's tool-name character set (letters, digits, `_`), so
  e.g. `server-time` becomes `server_time`; the live run above predates
  that final tidy and used `server-time`/`blocked_tool_py`-style ids.

## Tests

- gimbal-ai: Registry fixtures (order, status, settings, secret words, file
  paths, unsupported kinds, Docker missing, mcpb/sse/local-HTTP), all pasted
  forms and Docker options left out, sandbox argv (routes, pasta, generated
  resolv, HOME, no XDG, cleared env, covers inside a granted home, own
  folder after covers, grants, plain shared network), Docker argv (digest,
  `--pull never`, `-e NAME`, only granted `-v`), blocked fixtures/model
  line/row error, local setting note, schema 1 → 2, pins change with
  version/artifact/command, unsandboxed id+pin, add/change/remove and log
  without values.
- sandbox integration (`crates/gimbal-ai/tests/sandbox.rs`, skipped with a
  line when bwrap/pasta/ip aren't found): secrets hidden even with a
  granted home; read-only vs read-write grant; 127.0.0.1 blocked and reached
  with the grant; private address fails at once; DNS + HTTPS; resolver in a
  blocked 100.64/10 range via a scratch DNS server in `unshare -Urn`.
- gimbald: file stays 0644, keeps `local_pages`, and the new policy action
  is `auth_admin` every time.
- gm-ui: adding from Registry search with More, plan settings and secret,
  progress, Test and row; Paste with kinds and unreadable text; Settings and
  access… with Run without the sandbox, Check for a newer version, Remove's
  dialog and key clearing; the D16 walk still passes.

## The checks

- **`scripts/check.sh`**: exit 0, "all checks passed" — fmt, clippy
  `-D warnings`, the tests on a private headless Mango (1,113 passed, 1
  ignored: gimbal-ai 165 + 6 sandbox, gimbald 2 + 78 session, gm-core 477,
  gm-system 75, gm-ui 294, plus the small binaries), the release build and
  `cargo deny check`. It ran with `RUST_TEST_THREADS=8`: on this desktop the
  pre-existing gm-system terminal test's 30 s limit was exceeded under full
  parallelism. The sandbox integration tests skipped inside check.sh (no
  passt/iproute2 on that shell's PATH); run separately with the store paths
  they all 6 passed, and `scripts/headless.sh` printed `private headless
  Mango` and left no `gtk4-broadwayd`.
- **`nix build .#packages.x86_64-linux.default --no-link`**: exit 0 (the
  final package built after the last edits).
- **`nix flake check --no-build`**: "all checks passed!" (packages,
  `nixosModules.default`, `nixosModules.gimbald`, `nixosModules.gimbal-ai`,
  and `checks.x86_64-linux.gimbald` evaluated; the VM check itself wasn't
  run here).
- Nothing was left listening on 13300–13302, 13310–13399 or 13500–13599
  except Kyle's own director on 13300; the Docker image pulled during the
  live check was removed (by `tools.remove`, then checked absent by digest),
  no container of ours stayed, and every process started here (the scratch
  director on 13420, the scratch 127.0.0.1:13591 server) was stopped by PID;
  the scratch tool folders under `/tmp/gimbal-live` were deleted.
