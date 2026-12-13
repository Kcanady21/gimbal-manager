# AI2 + AI3: Local AI's models and engines

**Released Dec 13, 2026 as 0.50.0** (Kyle: "Release AI1 + AI2"): tag `v0.50.0`
at `06a0891` ("Release 0.50.0" on `0f21fac` AI2 + AI3, on `12263bc` AI1);
check.sh passed on the release commit (878 tests). gimbal-nix
main=stable=`1eb0946` (with `b2ddd20`, Part B's `gimbal-maya models|delete-plan|delete`);
Kyle's system built with `gimbal-manager-0.50.0` and that gimbal-maya; cache
gimbal-cache `e63c4ae` (14 paths, verified). Built Dec 12 (Kyle: "Build AI1, then AI2"). Brief:
`../gimbal-manager-prompts/AI2-models-and-engines.md`; plan `SCOPE-AI.md`
(AI-D6, AI-D9, AI-D11, AI-D12, D16/AI-D2). Builds on AI1 (`12263bc`).

## What changed

### The AI tab's layout (decision 1)

- The AI tab is a split view with a sidebar: **Assistant** (AI1's page,
  unchanged, with "Use AI and agents" at its top) and **Local AI**. AI8 adds
  Tools later.
- **With AI off** the sidebar is hidden and the tab shows the Assistant page,
  which shows only the switch and its line (AI-D2). Turning AI on shows the
  sidebar; turning it off hides it again and goes back to Assistant.
- It's an `adw::OverlaySplitView`, not Settings' `NavigationSplitView`: only
  the overlay one can hide its sidebar whole (`show-sidebar`). On a narrow
  window the sidebar overlays the page. Kyle may prefer another look at
  review.
- Local AI holds **Models** (with "Folders Gimbal looks in" and **Add a
  folder…** under the rows) and **Engines**. Later briefs add Recommended,
  Install a model…, Use from other apps and devices and Advanced.

### `crates/gimbal-ai` (decisions 2, 3)

A library: no GTK, no glib (its only dependencies are serde, serde_json and
rustix). The module docs say it's the start of the director (AI-D11).

- **Its files:** `~/.config/gimbal-ai/settings.json` (schema 1: the models
  folders with `by_hand`, `last_drive`, `per_drive`, `maya_folder_added`) and
  `~/.local/state/gimbal-ai/catalog.json` (each models folder's last scan,
  with its drive's UUID and name). Both are written whole (temp + rename).
  Every path honours `XDG_*`, `HF_HOME` and `HF_HUB_CACHE`.
- **GGUF headers** (`gguf.rs`): a buffered reader through the key–value
  section only. Arrays are skipped by their lengths (string arrays one length
  at a time, never read into memory), and a counting test proves nothing past
  the header is read. A broken header is an error ("Can't read this file" on
  the row), never a panic. Every cut of a header was tried in a test.
- **Finding** (`scan.rs`, `finder.rs`):
  - single GGUFs and split sets (one row, total size; a missing part says so);
  - projectors (`mmproj*`) and drafters (`*draft*`, `*dflash*`) count with
    the models beside them, never as rows;
  - safetensors folders (`config.json` + `*.safetensors`);
  - the Hugging Face cache, each `models--owner--repo` through its snapshots,
    blobs counted once;
  - one row per file by device + inode (hard links, symlinks, two folders);
  - depth 6, hidden folders skipped, symlinked folders never followed.
- **Engines' files:** a file an engine owns is that engine's row. Maya's
  folder and the files its config names (its `--ablate` direction in
  `~/Maya-models/refusal-directions`), Ollama's blobs and Strata's model
  folder are claimed, and what the file says (bits, trained context) fills
  in what the engine didn't.
- **Row words:** "4-bit, 31 GB" (from `general.file_type`, else the file
  name's tag, else Maya's "4.0bpw"); the drive's name as the drive question
  and Drives say it; the installed engines that have it, or that open it as it
  is (llama.cpp: any GGUF; vLLM: a safetensors folder); the context ("1M
  context" when an engine sets it, else "up to 128K context" from the GGUF);
  **Loaded**.
- **The catalog:** a folder that isn't there while its drive (by UUID) isn't
  mounted keeps its models, greyed: "on a drive that isn't connected". They
  can't be opened, removed or shown in Files. A drive that's back is scanned
  fresh.

### What each adapter calls (T4)

| Engine | Finds it | Models | Loaded / unload | Remove |
| --- | --- | --- | --- | --- |
| Project Maya | `gimbal-maya` on the PATH, then `gimbal-maya models` (version and running come with it; **no** `status`, which asks GitHub every time) | `gimbal-maya models` (Part B). Older system: Maya's `maya-*.json` read for showing only, version from gimbal-maya's settings, running from Maya's own `GET /status` on its config's port | the listing's `running`; unload = `gimbal-maya stop` | `gimbal-maya delete-plan NAME`, then `gimbal-maya delete NAME`. Older system: "Needs a Gimbal OS update" |
| Ollama | `ollama`, `ollama --version`; running = `GET 127.0.0.1:11434/api/version` | `GET /api/tags`, `POST /api/show` (`num_ctx`, `<arch>.context_length`); files from the manifests when the store is readable (`$OLLAMA_MODELS`, `/var/lib/ollama/models`, `~/.ollama/models`) | `GET /api/ps`; `POST /api/generate {"keep_alive": 0}` | `DELETE /api/delete {"model": NAME}` (needs the service; the plan lists the blobs no other model uses, or "Ollama's files for NAME" when its folder isn't readable) |
| llama.cpp | `llama-server`, `llama-server --version` | none of its own: any GGUF | not in this brief | the files |
| LM Studio | `lms`, `lms version`; running = `GET 127.0.0.1:1234/api/v0/models` | its folder (`downloadsFolder` in `~/.lmstudio/settings.json`, else `~/.lmstudio/models`), scanned as files | `lms ps --json` while its server answers; `lms unload ID` | the files (LM Studio reads its folder again when it next opens: from its docs, **not tried**, LM Studio isn't installed here) |
| vLLM | `vllm`, `vllm --version` | none of its own: safetensors folders | not in this brief | the folder |
| Strata | its `appimages` entry in `/etc/nixos/apps.json` (the version there) | the non-empty folders in `<data_dir>/Models` (`data_dir` in `~/.local/share/strata/app-settings.json`), plus the `~/.local/share/strata/install/*.json` configs that name them | `GET /v1/models` on the port in its launch file (`launch/*.json` in its state folder), only when there is one: no port is guessed | its folder and the configs that name it, as files. Strata's docs (0.2.30) have no route to list, unload or delete models, and `strata models remove` leaves the files. A model Strata has loaded can't be removed (it can't be unloaded from outside) |

Versions here, Dec 12: gimbal-maya (system) older than Part B, Maya v1.2.11;
Strata 0.2.30; nixpkgs (pinned): ollama 0.40.17, llama-cpp/-rocm/-vulkan
1.0.0, vllm 0.34.0, lmstudio 0.4.28 (unfree, `lms` in its `bin`).

An engine that isn't installed costs nothing: a test checks that no port is
asked and no command is run. Requests have a 1 s connect timeout and run off
the main thread.

**Strata's two folders:** in `~/Documents/Strata`, `models` is a symlink to
`Models` (made Nov 22), so the two names are one folder. Strata's log says it
uses `/home/kyle/Documents/Strata/Models`. Its desktop host listened on
`127.0.0.1:47831` on Dec 12 (`shell-prefs.json` `"port": 0` means any free
port), but that's the app's own control host, not the model server; Strata's
docs put the model server at `127.0.0.1:8080` by default, which is Maya's
port here, so Gimbal asks only a port Strata's launch file names. Its data
folder also holds `dflash2/` (a 340 MB drafter for a Qwen 3.8 model deleted
Nov 19): a drafter alone isn't a row.

### The Engines group (T4)

All six, always. Installed: "Version X · Running/Not running · N models ·
Updates with Gimbal OS" (Strata: "Updates through the Library"). Not
installed, by D13 (gm-core `local_ai`):

- **Ollama, Project Maya:** the Store's recipe page (`for_recipe`) with its
  own dialog;
- **llama.cpp:** the Store's page for the NixOS package for this computer's
  card. ROCm targets come from the kernel's `gfx_target_version`
  (`/sys/class/kfd`): `llama-cpp-rocm` on an AMD card in nixpkgs' ROCm
  targets (gfx900 … gfx1201, read from the pinned
  `rocmPackages.clr.gpuTargets`), `llama-cpp-vulkan` on any other card,
  `llama-cpp` with none. Kyle's desktop: two gfx1100 (RX 7900) and the
  processor's gfx1036 → `llama-cpp-rocm`.
- **LM Studio:** the Store's page for `lmstudio`, whose row says "Not open
  source" the way the Store does.
- **vLLM:** no Install. Gimbal's nixpkgs sets neither `cudaSupport` nor
  `rocmSupport` (checked), so its `vllm` is built for the processor only. The
  row says: "vLLM needs an NVIDIA graphics card, or an AMD card ROCm
  supports. Gimbal OS's vLLM package isn't built for either card yet."
- **Strata:** its latest GitHub release's `Strata-*-linux-x86_64.AppImage`
  is downloaded, then opened in the Store's AppImage preview, whose Install
  goes through gimbald (P5a). When that install finishes and Strata has no
  data folder yet, AI-D12's question asks where, and Strata's `data_dir` is
  set to a `Strata` folder there (its other settings kept, the file private).
  Strata's minimum is set at 25 GB (its docs give none; its models are
  15–30 GB).

### Remove (T5, AI-D9)

The dialog: "Delete NAME?", then "N files and folders, SIZE on DRIVE.", every
file or folder that goes (a scrolled list, with the count), what stays and
why, the snapshot line when it applies, and "This deletes them for good. It
can't be undone." **Delete** is destructive and Cancel is the default.

- **Loaded:** the engine unloads it first; if it can't, nothing is deleted
  and the dialog says why.
- **Through the engine** where it has a removal of its own: Maya's
  `delete-plan` and `delete`, Ollama's API.
- **Plain files:** exactly the files listed. A projector another model beside
  it uses stays (and the dialog says so). A link out of the model's folder
  goes as a link only. A chosen folder, or the folder it was found in, is
  never deleted (a safetensors model directly in a chosen folder says so
  instead). A Hugging Face repo goes as its whole `models--owner--repo`
  folder, unless another model is in it.
- **Space that comes back later:** when files are in the home folder and not
  in a subvolume of their own, and the snapshot tool's `space.json` (what
  Storage reads) counts snapshots, the dialog says "The space comes back as
  the home folder's hourly snapshots expire." Kyle's `~/Maya-models` is its
  own subvolume (inode 256), so Maya's dialog doesn't say it.
- **Can't remove:** a read-only drive, a folder the person can't write to,
  an engine's error, Maya before the system update: said plainly, nothing
  partial without naming what went.
- **The log:** `~/.local/state/gimbal-ai/log`, one line per thing removed
  (time, "removed", model, path, bytes).

### Where things go (T6, AI-D12)

- gm-core `place`: the drives (lsblk, now with UUID), each engine's needs
  (minimum free space, hard disks allowed or not, its first-time pick), each
  drive's folder (the engine's own saved folder when it's on that drive, else
  the one used there before, else `Models` at its top), the drive used last,
  room checks, and the subvolume rule as a decision
  (`as_subvolume`). gm-system `local_ai::make_models_folder` applies it with
  `btrfs subvolume create`. gimbal-maya's `make_big_folder` keeps its own
  copy of the rule for Maya.
- gm-ui `place_ui`: the dialog. It's titled "Drive" then "Folder", both
  prefilled. The answer joins `gimbal-ai`'s models folders and is remembered
  as that drive's folder and the drive used last.
- **Maya's question is a use of it**, worded as before ("Where should Maya
  keep its models?"). Its first-time pick stays Maya's own (the roomiest NVMe
  that isn't the main drive), so its existing tests keep their meaning;
  everything else starts on the main drive. A new Maya install's default is
  now `Models`, not `Maya-models`. An existing install keeps its folder:
  `~/Maya-models` is added to the models folders the first time Local AI
  opens (once).
- The existing Maya-question tests pass, changed only for the folder name.

### Search, D16, names (T7)

- Settings search has a **Local AI** entry (local ai, models, engines, gguf,
  ollama, llama, maya, lm studio, vllm, strata). It lists the page by name
  only, only while AI is on, and opens the AI tab on Local AI.
- Every Local AI widget's name starts `agent-local-`; the AI tab's sidebar
  is `agent-ai-sidebar`.
- With AI off: no sidebar, no Local AI, no scan (`scans` stays 0, and no
  engine is asked: the recorded runner's `calls` file is never made).
- No "GGUF" or "safetensors" in a row's main line; the opened row's
  **Format** says it.

### Drives mounted or unmounted

The brief points at "the udisks watch the Drives page already has". There
isn't one: the Drives page reads udisks each time it's shown. Local AI uses
GIO's `VolumeMonitor` (`mount-added`, `mount-removed`) and looks again while
it's on screen.

## Part B: gimbal-nix `packages/gimbal-maya` (`b2ddd20`)

- `share/gimbal-maya/models.py`, a small bridge run in Gimbal's Maya
  environment from the clone, imports the clone's own `serve/models.py`
  (whatever Maya release is installed):
  - `gimbal-maya models`: one entry per config from Maya's `describe()`: the
    API name (`public_name`), `model_name`, the pack, the context it sets,
    the trained context, the folder's total bytes, `runs_from()` plus the
    existing files its command line names, `running`, `ok`, `missing`; with
    the installed release and whether Maya runs. No network.
  - `gimbal-maya delete-plan NAME`: Maya's own `delete_plan()`.
  - `gimbal-maya delete NAME`: Maya's own `delete(…, files=True)`. A running
    Maya is stopped first only when NAME is the model it runs, and only once
    it's idle (`/status`: not busy, nothing queued; it waits up to 2
    minutes, else refuses: "Maya is answering a request right now, so it
    wasn't stopped and nothing was deleted."). The Nov 19 freeze was a stop
    mid-answer.
- Built on HANDOFF-20 (already in stable); its subcommands and tests kept.
- `checks/maya-recipe.nix` section 5 runs all three against a fake clone
  whose `serve/models.py` records what it's asked, and a fake Maya that also
  answers `/api/ps`: an empty list before Maya's code is there, the listing,
  both name forms, an unknown name, a busy Maya refusing the delete of its
  running model, a delete of another model with no stop, and the running
  model deleted after an idle stop.
- `nix build .#checks.x86_64-linux.maya-recipe`: passed.
- Read-only on Kyle's clone with the built package (real Maya environment):
  `gimbal-maya models` lists `maya-qwen4-fitq-4.0bpw` (Qwen4-35B-A3B,
  FITQ-4.0bpw, 1M context, 31,097,182,226 bytes) in 0.34 s, and
  `delete-plan` gives Maya's own plan: the whole
  `~/Maya-models/Qwen4-35B-A3B` folder. `delete` was never run on real files.

Until this `gimbal-maya` is on the system, Maya's rows show and open, and
Remove says "Needs a Gimbal OS update".

## Tests

- **gimbal-ai** (43 unit tests):
  - GGUF headers: name, file type, context length (also when the
    architecture comes later), split parts, a 200,000-entry vocabulary
    skipped, nothing past the header read (a counting reader: under 10 KB of
    a 50 MB file), broken headers and every cut of one.
  - Finding: a split model, a projector beside its model, a hard link and a
    symlink to one file (one row), a safetensors folder, a hidden folder
    skipped, a missing part, an unreadable header, the Hugging Face cache
    with symlinked blobs in two snapshots (one row, blob counted once),
    drafters alone not rows, Maya's files as Maya's row.
  - Adapters against recorded answers (`sys::Recorded`): Maya's `models`,
    `delete-plan`, `delete` and the older system; Ollama's `/api/tags`,
    `/api/ps`, `/api/show`, unload and delete, and a readable store without
    the service; `lms ps --json` and `lms unload`; Strata from `apps.json`,
    its data folder, its configs; an engine that isn't installed costs
    nothing.
  - Removal: exactly the files listed go (a projector Q8 also uses stays),
    the chosen folder stays, a symlink out isn't followed, a Hugging Face
    repo goes whole, a safetensors model in a chosen folder is refused, the
    snapshot line only when it applies, the log.
  - The catalog: a drive that goes away keeps its models greyed; one that
    comes back is fresh; a mounted drive whose folder is gone drops it.
- **gm-core:** `place` (per-drive folders, `Models`, the main drive first,
  the drive used last, the engine's saved folder, each engine's minimum and
  hard disks, the subvolume rule), Maya's question tests (folder name only),
  `local_ai` (AMD targets from the kernel's numbers, llama.cpp's package
  per card with Kyle's cards, D13, vLLM refused on every card), search
  (Local AI by its name).
- **gm-system:** ROCm targets from kfd by device, snapshots from
  `space.json`, Strata's `data_dir` set with its other settings kept and the
  file private, a models folder outside the home folder.
- **gm-ui (private display):** the sidebar with AI on; no sidebar and no
  scan with AI off (and none in the D16 walk); the fixture's models and all
  six engines with their texts and Install buttons; a greyed model on a
  missing drive; Remove's dialog for a plain file and Delete removing
  exactly the scratch files (two log lines); Maya's dialog from recorded
  `delete-plan` JSON, cancelled, with no `delete` run; Add a folder… and
  Stop looking here; search "models" (one Local AI result, opening the AI
  tab on Local AI; none with AI off); Maya's existing question tests with
  `Models`.

## `scripts/check.sh`

**All checks passed** (Dec 12): `cargo fmt --check`; clippy `-D warnings`;
the tests on a private headless Mango (`headless.sh: private headless
Mango`; no `gtk4-broadwayd` left): **878 passed, 0 failed**; the release
build; `cargo deny check` (advisories, bans, licenses, sources ok). Earlier
runs on the way: the test at its time limit (below) failed until it was
changed, and the known search-scroll flake ("scrolled past it") showed once
in three full runs.

## The scan's time on Kyle's desktop

`target/release/examples/gimbal-ai-scan ~/Maya-models` (read only, scratch
`XDG_CONFIG_HOME`/`XDG_STATE_HOME`, nothing saved), three runs each:

- with the system's `gimbal-maya` (older than Part B, so Maya's configs are
  read directly): **13 ms**;
- with Part B's `gimbal-maya` first on the PATH (Maya's own Python through
  the bridge, in Maya's environment): **342–382 ms**, nearly all of it
  Python starting and importing Maya's modules.

Well under a second either way, with Maya's 31 GB (29 GiB) model; rows show
as they're found.

## The read-only live run (Kyle's desktop, Dec 12)

Before the run, the scan listed: **Qwen4-35B-A3B**, 4-bit, 31 GB, on the
main drive, Project Maya, 1M context, not loaded; Strata 0.2.30 installed
with no models (its `Models/ling-3.2-air` is empty); Ollama, llama.cpp,
LM Studio and vLLM not installed.

The run: a private Broadway display, a private D-Bus, scratch
`XDG_CONFIG_HOME` (with `agents.json` on and a copy of gimbal-maya's
settings) and `XDG_STATE_HOME`, Kyle's real home for reading, Part B's
`gimbal-maya` first on the PATH, `gimbal-manager --ai`.

- Local AI showed exactly that list: "Qwen4-35B-A3B · 4-bit, 31 GB · Samsung
  SSD 990 EVO 1TB · Project Maya · 1M context"; Engines: Project Maya
  "Version 1.2.11 · Not running · 1 model · Updates with Gimbal OS", Strata
  "Version 0.2.30 · Not running · No models · Updates through the Library",
  Ollama, llama.cpp and LM Studio "Not installed" with Install ("Not open
  source" for LM Studio), vLLM's line without Install.
- The opened row: `~/Maya-models/Qwen4-35B-A3B`, "Project Maya model,
  FITQ-4.0bpw", Show in Files, Remove….
- Remove's dialog from Maya's own `delete-plan`: "1 file or folder, 31 GB on
  Samsung SSD 990 EVO 1TB.", `~/Maya-models/Qwen4-35B-A3B (31 GB)`, no
  snapshot line (it's its own subvolume), "This deletes them for good. It
  can't be undone." **Cancelled.** Afterwards the folder was still
  31,097,182,226 bytes and gimbal-maya's log had no delete.
- `~/Maya-models` joined the scratch `gimbal-ai` settings once
  (`maya_folder_added`).

## Screenshots (`AI2-models-and-engines/`)

- `ai-tab-sidebar.jpg`: the AI tab with AI on: Assistant and Local AI.
- `live-local-ai.jpg`, `live-row-open.jpg`, `live-remove-dialog.jpg`: the
  live run on Kyle's real stores.
- `fixture-local-ai.jpg`: the test data (`GIMBAL_MANAGER_FAKE_APPS`): the
  loaded model first; a Hugging Face model; Gemma with its projector; a
  model on a drive that isn't connected, greyed; Ollama's model with its set
  context; a split set as one 48 GB row.
- `fixture-remove-dialog.jpg`: Remove for a plain GGUF and its projector
  (cancelled).

Broadway aborted once more in the fixture run (`broadway-output.c:458`, its
known bug); the run was restarted. One click on a row looked lost until the
page was reloaded (a stale repaint).

## Not checked here (Kyle's, or later)

- Strata's Install end to end (GitHub's latest release, the download, the
  Store's AppImage preview, then the drive question and its `data_dir`): the
  parts are tested, the whole needs a computer without Strata.
- Ollama, LM Studio and vLLM against the real programs (none installed): the
  adapters are tested against their documented answers only. LM Studio
  reading its folder again after a removal is from its docs.
- A drive plugged in or out while Local AI is open (GIO's mount signals).
- A real delete. Only scratch files were deleted.

## Kyle's checks after release

1. Gimbal OS updated (so `gimbal-maya models` is there): the AI tab →
   Local AI lists Qwen4-35B-A3B with its 31 GB, the 990 EVO and 1M context.
2. Project Maya's row in Engines says its version, and Running while Maya
   runs (its row then says Loaded).
3. Remove… on a model you don't want any more: the dialog's list, then
   Delete (or Cancel to only look).
4. AI off: the tab shows only the switch; searching "models" finds nothing.

## A test that sat at its limit (found while checking AI2)

`too_little_space_for_the_next_gimbal_os_is_said_with_a_way_out` (M37's
Library → Free up space) failed in every full gm-ui run with AI2 and passed
alone. Timed: late in the whole suite, the one `spin()` after its click takes
**1.574 s on AI1's commit** and **1.643 s with AI2**, and the mark it checks
for goes after 1.6 s. AI2's six extra tests (more live test windows) pushed it
over. The mark is added the moment the group opens, so the test now checks it
right after the click; what it tests is unchanged. Why one main-loop pass
there takes 1.5 s late in the suite (alone: well under 0.1 s) isn't known yet:
it was so before AI2, and it's worth a look of its own.
