# The install-script test set (P6c4)

Real install scripts (`curl … | sh`), each run in Gimbal Manager's real
sandbox in the **build VM**, compared with what Gimbal should make of them.
Brief: `../../../gimbal-manager-prompts/P6c4-install-script-test-set.md`.
Real scripts never run on Kyle's desktop: `run.sh` only drives the VM.

## Files

- `scripts.json`: the set. Each script has the vendor's documented
  command, the Linux it's shown (`this-system`, or `ubuntu` where Gimbal's
  entry or recipe says so), whether to install it into a scratch home, and
  its `expect` block. `answers` (P6d) are typed into the installer's
  questions in order (`""` = the default, Enter; `"!stop"` presses Stop);
  a question with none left gets the default. A script that `recipe`
  names is covered by that Gimbal recipe (Ollama's).
- `libraries.json`: Debian library names whose file doesn't follow Debian's
  naming (`files`), or that hold no library (`skip`).
- `run.sh`: copies this repo to the VM, builds `gm-sandbox`, runs
  `vm-run.py` and `vm-libraries.py` there, brings the results back to
  `results/<date>/raw/`, and writes `results/<date>/REPORT.md` with
  `check.py`.
- `vm-run.py` (in the VM): each script through `gm-sandbox --json` with a
  scratch home under `~/p6c4-runs/` (deleted afterwards); installed
  commands are run once with `--version`. gm-sandbox gets the PATH the
  Store has, the system's programs and bubblewrap and no compiler, and it
  stops if a compiler is on it (M42 A4: a build shell's gcc and make once
  hid that the sandbox had none). The build tools must come from
  gimbal-nix's `/etc/gimbal/sandbox-tools` (M42 A1); `environment.json`
  records the PATH and that folder.
- `vm-libraries.py` (in the VM): every entry in gimbal-nix's
  `lib/deb-depends.nix` must contain the library file its Debian name
  promises (`libfoo3` → `libfoo.so.3`, `libatk1.0-0` → `libatk-1.0.so.0`).
- `check.py`: the comparison; `test_check.py` its tests
  (`python3 -m unittest test_check`, in this folder).

## Results

- **pass:** as expected.
- **changed:** different, but nothing Gimbal promises broke: a new
  not-needed line, a new command, a line gone, a new "can't do" line in a
  script no recipe stands for.
- **fail:** a recipe's script records a line the recipe doesn't cover; a
  line Gimbal translated isn't any more; the script ends differently (a
  failed download included); an expected command is gone or its
  `--version` stops working; the command no longer matches its Gimbal entry
  or recipe; a link in Gimbal's index has no script here; a library entry
  lacks its file.

Lines are compared by `translate::line_key`, so `sudo -E sh -c`, `-qq` or a
different package order don't count as changes.

## When to run it (T7)

Before every Gimbal Manager or gimbal-nix release that touches translation
(`translate.rs`, `sandbox.rs`, recipes, `deb-programs.nix`,
`deb-depends.nix`, `install-commands.nix`), and whenever Kyle asks. Deploy
the gimbal-nix to test to the VM first (from `git archive HEAD`, not
`tools/deploy`, when its working tree has someone else's changes), start
the VM, then:

```bash
tests/install-scripts/run.sh
```

## Updating what's expected

A new script has no `expect` block and shows as "new". After a run,
`python3 check.py results/<date>/raw --propose` prints a block for each;
check it by hand against the script's source before copying it in. When a
"changed" result is fine, take the new block the same way.

## Adding a script

A new link in `lib/install-commands.nix` or a recipe's `links` makes the
coverage check fail until a script here is that link: Gimbal can't work
out the vendor's full command from its stored key, so it's added by hand
with the vendor's documented command.
