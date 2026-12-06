# M4: Settings → Sound

Built by Claude, Dec 6, 2026. Kyle: "Build as written but include a
louder than 100% switch". The brief is `../gimbal-manager-prompts/M4-sound.md`.
It's the first page under D17: a full page that acts on the sound system and
never on Noctalia's settings. Logs are in `../gimbal-nix-prompts/m4-logs/`.

Version: Gimbal Manager 0.14.0, released Dec 6 (tag `v0.14.0` at `882bf48`; gimbal-nix `5e699d6`, `deploy-release.log`, `publish-cache-5e699d6.log`). Kyle: "You don't need to hold the release for the laptop checks". No gimbal-nix change is needed beyond
the usual input bump (see SD1).

**Two builds.** The first (`4a4782e`) used PipeWire's own tools, because the
PulseAudio development files weren't installed. Kyle then installed
`libpulse-dev` ("Installed libpulse-dev, switch to libpulse"), and the
second build follows the brief's SD2: the PulseAudio API through libpulse.
These notes describe the libpulse build; the tools version is in git history.

## What was built

### gm-core: `sound.rs`

A neutral model with no PulseAudio types (gm-system converts):

- **The state:**
  - outputs and inputs (volumes per channel, mute, plugged in, card,
    Bluetooth, their ports and the active one);
  - apps playing sound (the output each plays on);
  - sound cards with their modes;
  - the default output and input.
- **Plain names (SD6),** from the device's description, port, card and API:
  - "Speakers", "Headphones", "Line Out";
  - "HDMI: LG ULTRAGEAR" from the monitor's EDID name;
  - a Bluetooth device's own name;
  - two that come out the same get their card added: "Microphone (USB 2.0
    Camera)".
- **The rows to choose from:** one per device, or one per port of a
  device with several. A laptop's Speakers and Headphones are one output
  with two ports, so each is a row. The same port name on two cards gets
  the card's name.
- **Volumes** are percentages per channel, as PulseAudio and `wpctl` show
  them. Setting a volume keeps the balance.
- **Balance** from left and right volumes, and back.
- **The slider's top (SD4, with Kyle's switch):**
  - with "Allow louder than 100 %" on, 150 %;
  - off, 100 %, or the value already set if that's louder;
  - never lowered by the page.
- **Modes in words:**
  - "Speakers and headphones and microphone", "HDMI 2", "Digital (S/PDIF)",
    "Pro audio", "Off";
  - a Bluetooth headset's many codec profiles become "Music: high quality,
    no microphone" and "Calls: with microphone", plus "Off".
- **`SoundSettings`:** `allowLouder` in `~/.config/gimbal/sound.json`.
  Gimbal Manager's own setting; Noctalia's overdrive isn't read.

### gm-system: `sound.rs`

- **`Sound::connect()`**
  - opens a PulseAudio context on PipeWire's PulseAudio server, on glib's
    default main loop (`libpulse-binding` 2.30.1 and
    `libpulse-glib-binding` 2.29.0);
  - subscribes to changes of outputs, inputs, apps, cards and the server's
    defaults, then reads the lists again, so every change shows live;
  - its callbacks only queue work for the main loop.
  - The crate keeps `#![forbid(unsafe_code)]`: the unsafe code is inside
    the bindings.
- **The setters,** one PulseAudio call each:
  - the default output and input;
  - a device's volume per channel (volume and balance);
  - mute;
  - a device's port (Speakers or Headphones);
  - a card's profile, by name;
  - moving an app to an output, or back to the default.
- **Test…:** `pw-play` plays the freedesktop sound theme's voice for one
  speaker.
- **The input meter:** `pw-record` at 8 kHz, peaks ten times a second, only
  while the page is shown.
- **`Sound::fake()`** for the UI tests.
- **`examples/gm-sound`:** list (with ports and the page's rows), default,
  volume, mute, balance, port, profile, move, test. It's also a flake package (`gm-sound`), for the VM.

### gm-ui: `sound_page.rs`

- **Settings → Sound**, after Displays, and `--sound`.
- **Output:**
  - the devices to choose from, each port its own row (not plugged in:
    dimmed, "Not plugged in"); choosing a port sets it, then makes its
    device the default;
  - Volume with mute;
  - Balance;
  - Test…;
  - Allow louder than 100 %.
- **Input:** the devices (ports as rows too), Volume with mute, and Level.
- **Apps playing sound:**
  - each app's icon, name and what it's playing;
  - its volume and mute;
  - its Output ("Default (Speakers)" or a device).
  - WirePlumber's notification sounds are named "System sounds".
- **Devices:** each card's Mode.
- **Connects only while shown.** Opening Sound connects; leaving it
  disconnects, so Gimbal Manager isn't a sound client the rest of the time.
- **Updates in place.**
  - Values change without rebuilding the page.
  - Rows are rebuilt only when devices or apps come and go.
  - A slider being dragged sends one change at a time, always ending on
    the last value.
- **"This computer's sound system isn't running"** when the server can't be
  reached.

## Different from the brief, or found while building

- **SD1: nothing to change.**
  - Build VM (`step0-vm.log`): PipeWire's PulseAudio server
    (`pipewire-pulse.socket`) and its ALSA part already run, and the
    freedesktop sound theme is installed.
  - Laptop at 192.168.1.3 (`step0-laptop.log`, read-only): the same, with
    its Ryzen and Radeon HDMI audio controllers listed.
  - So gimbal-nix is unchanged.
- **SD2: libpulse, as the brief says,** after a first build on PipeWire's
  tools.
  - The tools build needed two fixes found in the VM: balance set on the
    card's port, and an app's output set by serial number.
  - The PulseAudio API needs neither: one call each, and PipeWire's
    PulseAudio server makes WirePlumber remember the choices.
  - The app links the PulseAudio client library (`libpulseaudio`, added to
    the flake's build inputs), so the package brings it along.
- **Ports as rows** (found on the laptop, before Kyle's checks). The first
  libpulse build showed each output by its active port only, so the
  laptop's Headphones didn't appear until plugged in and couldn't be
  chosen. SD3 asks for each as a row, dimmed when not plugged in. Now it
  is: the laptop lists Speakers, Headphones (not plugged in), Internal
  Microphone and Headset Microphone (not plugged in) (`laptop-3-ports.log`).
- **An app's drop-down shows where it actually plays.**
- **Mute buttons show a speaker, or a crossed-out speaker when muted.**
  Volumes show "%". Both came from the VM screenshots.
- **Every device choice draws as a round radio button,** also when a list
  has only one device (GTK draws a lone choice as a checkbox; each list now
  has a hidden first member). Seen in the VM: the single Line In was a
  square checkbox, now round (`screens/m4-pulse-3.png`).

## Checks

- **[observed] `scripts/check.sh` passes** (`m4-logs/check.log`).
  - **gm-core: 157.** New: names (one card, two cards, HDMI, Bluetooth,
    twins), ports as rows, volumes, balance and the slider, modes, the
    setting.
  - **gimbald: 43**, unchanged.
  - **gm-system: 35.** New: the stand-in's calls and changes, channel
    words.
  - **UI: 99**, 6 new:
    - the devices, volume, mute, balance, choosing an output and the input;
    - Headphones dimmed as "Not plugged in", and choosing it sets the port
      before the default;
    - the louder switch, and 126 % shown and not lowered;
    - an app's volume, output and mute;
    - cards' modes (wired and Bluetooth);
    - following changes made elsewhere, a new app, Test…;
    - an app playing elsewhere;
    - "isn't running".

    The AI-off walk passes with the page in it.
- **[observed] The build VM, libpulse build.**
  - **Setup:**
    - `VMSOUND=1` (an emulated Intel HDA card);
    - an installed-style config built from this tree;
    - VM-only autologin (WirePlumber takes a sound card only for the seat's
      active session) and `pactl`.

    These were removed afterwards: the VM is back on gimbal-nix `df196ac`
    (`deploy-normal.log`, the same system as before).
  1. **Step 0** (`step0-vm.log`): see SD1.
  2. **The list** (`vm-8-libpulse.log`): the card's Line Out and Line In,
     two virtual outputs, and the card's modes.
  3. **Defaults, volume, mute, balance** (`vm-8-libpulse.log`):
     - each default shown by `pactl`;
     - volume 65 % and mute by `wpctl get-volume`;
     - balance by `pactl`: left 65 %, right 32 %, then even;
     - a `wpctl` change (30 %) seen by `gm-sound`.
  4. **An app** (`vm-8-libpulse.log`):
     - its volume (70 %);
     - moved to a virtual output;
     - played again: back on that output (WirePlumber remembered it);
     - back to the default.
  5. **A card's mode:** "Speakers and headphones" (the input went away),
     then back with the microphone.
  6. **Connects only while shown** (`vm-9-connect-while-shown.log`):
     PulseAudio clients named Gimbal Manager: 0 on Displays, 1 on Sound,
     0 back on Displays.
  7. **In the real session** (`screens/m4-pulse-*.png`):
     - the page and Noctalia's bar both at 45 % after `wpctl` set it from
       outside;
     - every device choice round.
  - **From the tools build, not repeated:** after a restart and a fresh
    login, the default output, volume, balance and mode were kept
    (`vm-6-relogin.log`). WirePlumber keeps these whichever way they were
    set.
- **[observed] The laptop, read-only** (192.168.1.3; a test build in
  `~/.cache/gimbal-m4-test/`, your user's Nix build, nothing on the system
  changed): `step0-laptop.log`, `laptop-2-list.log`, `laptop-3-ports.log`.
  Speakers at 70 %, Internal Microphone, both cards' modes (the Radeon HDMI
  card offers only Off and Pro audio with no monitor connected), Zen
  playing on the speakers. Setting a port wasn't tried remotely: it's
  Kyle's check 1.
- **Not checked:**
  - **Test… and the level meter with real sound.** The VM's card plays
    into nothing and records silence; the meter stayed at zero, as it
    should. The UI tests cover Test…'s buttons.
  - **Headphones plugged in, HDMI sound, Bluetooth modes:** laptop checks.
  - **Clicking in the VM session:** no input injection. The UI tests cover
    the page, and the VM used the same calls through `gm-sound`.
  - **The keyring prompt** in the screenshots comes from the VM-only
    autologin; no password was entered.
- **VM tooling:** `tools/run-vm.sh` takes `VMSOUND=1`, documented in the
  VM's README.

## Real hardware (Kyle, on the laptop)

1. **Speakers, then headphones.** Plug in headphones: the page follows.
   Use Test… on each.
2. **HDMI sound.** Choose a monitor's or TV's HDMI sound: its mode under
   Devices, then the output.
3. **A Bluetooth headset.** Switch between Music and Calls; in Calls the
   microphone appears under Input.
4. **Move an app.** With Spotify or a browser playing, change its Output;
   it should stay there next time it plays.
5. **Allow louder than 100 %.** Turn it on, then go above 100 %.
6. **Noctalia in step.** Change the volume in Noctalia and in Gimbal
   Manager: each follows the other.
