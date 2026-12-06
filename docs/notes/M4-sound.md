# M4: Settings → Sound

Built by Claude, Dec 6, 2026. Kyle: "Build as written but include a
louder than 100% switch". The brief is `../gimbal-manager-prompts/M4-sound.md`.
It's the first page under D17: a full page that acts on PipeWire and never
on Noctalia's settings. Logs are in `../gimbal-nix-prompts/m4-logs/`.

Version: Gimbal Manager 0.14.0 (local). No gimbal-nix change is needed (see
SD1).

## What was built

### gm-core: `sound.rs`

- **Reading.** PipeWire's objects (as `pw-dump` gives them), merged with
  `pw-dump --monitor`'s updates (an object with `"info": null` is gone),
  are read into the model:
  - outputs and inputs;
  - apps playing sound;
  - sound cards with their modes;
  - the defaults.
- **Plain names (SD6).**
  - A sound card's port: "Speakers", "Headphones", "Line Out".
  - "HDMI: LG ULTRAGEAR" from the monitor's EDID name.
  - A Bluetooth device's own name.
  - Two that come out the same get their card added: "Microphone (USB 2.0
    Camera)".
  - Outputs not plugged in come from the port's availability.
- **Volumes.** Linear in PipeWire, the cube root on the page: 0.064 is 40 %.
- **Balance** from left and right volumes, and back.
- **The slider's top (SD4, with Kyle's switch):** 150 % with "Allow louder
  than 100 %" on. Off, it's 100 %, or the value already set if that's
  louder; it's never lowered by the page.
- **Modes in words.**
  - "Speakers and headphones and microphone", "HDMI 2", "Digital
    (S/PDIF)", "Pro audio", "Off".
  - A Bluetooth headset's many codec profiles become "Music: high quality,
    no microphone" and "Calls: with microphone", plus "Off".
- **`SoundSettings`:** `allowLouder` in `~/.config/gimbal/sound.json`.
  Gimbal Manager's own setting; Noctalia's overdrive isn't read.

### gm-system: `sound.rs`

- **`Sound::connect()`** follows `pw-dump --monitor`, so every change shows
  live.
- **The setters:**
  - `wpctl` for the default, volume, mute and a card's mode;
  - `pw-cli` for balance;
  - `pw-metadata` to send an app to an output.
- **Tests:** `pw-play` plays the voice for one speaker, through the
  freedesktop sound theme.
- **The input meter:** `pw-record` at 8 kHz, peaks ten times a second,
  only while the page is shown.
- **`Sound::fake()`** for the UI tests.
- **`examples/gm-sound`:** list, default, volume, mute, balance, profile,
  move, test. It's also a flake package, for the VM.

### gm-ui: `sound_page.rs`

- **Settings → Sound**, after Displays, and `--sound`.
- **Output:** the devices to choose from (not plugged in: dimmed), Volume
  with mute, Balance, Test… and Allow louder than 100 %.
- **Input:** the devices, Volume with mute, and Level.
- **Apps playing sound:** each app's icon, name, what it's playing, volume,
  mute and Output ("Default (Speakers)" or a device). WirePlumber's
  notification sounds are named "System sounds".
- **Devices:** each card's Mode.
- **Updates in place.** Values change without rebuilding the page, and rows
  are rebuilt only when devices or apps come and go. A slider being dragged
  sends one change at a time, always ending on the last value.
- **"This computer's sound system isn't running"** when PipeWire doesn't
  answer.

## Different from the brief, or found while building

- **SD1: nothing to change.** Step 0 in the build VM (`step0-vm.log`):
  PipeWire's PulseAudio server (`pipewire-pulse.socket`) and its ALSA part
  already run, and the freedesktop sound theme is installed. So gimbal-nix
  is unchanged. The laptop wasn't reachable for its own step 0.
- **SD2: PipeWire's own tools, not libpulse** (the brief's alternative).
  Kyle's desktop has no PulseAudio development files and there's no sudo
  to add them. PipeWire's tools need no C library and no unsafe code, and
  they're PipeWire's own way, which also suits D17.
- **Balance goes to the card's active port** (found in the VM). On a sound
  card, the node's own volumes weren't what the card used: `pactl` still
  showed 65 % on both sides. It's now set on the port (`Route`, `save:
  true`), as `wpctl` sets volume, and WirePlumber kept it after a
  restart. Outputs without a port (virtual ones) use the node.
- **An app's output is set by the output's serial number** (found in the
  VM). Set by name, WirePlumber moved the app but didn't remember the
  choice. Set by serial, the way PipeWire's PulseAudio server does it, the
  app went back to that output when it played again; back to the default,
  WirePlumber forgot it.
- **An app's drop-down shows where it actually plays.** WirePlumber clears
  the choice once it has linked the app, so it can't be read back.
- **Mute buttons show a speaker, or a crossed-out speaker when muted.**
  Volumes show "%". Both came from the VM screenshots.
- **The default falls back to the one in use** when WirePlumber's preferred
  device isn't connected (seen in a read-only listing on Kyle's desktop:
  his chosen headset was off).
- **`pw-cli`'s own output is silenced** in the app.

## Checks

- **[observed] `scripts/check.sh` passes** (`m4-logs/check.log`).
  - **gm-core: 157.** New: reading the graph, HDMI and unplugged, the
    default's fallback and twins, volumes, balance and the slider, modes,
    the setting.
  - **gm-system: 35.** New: the stand-in's calls and changes, channel
    words.
  - **UI: 99**, 6 new:
    - the devices, volume, mute, balance, choosing an output and the input;
    - the louder switch, and 126 % shown and not lowered;
    - an app's volume, output and mute;
    - cards' modes (wired and Bluetooth);
    - following changes made elsewhere, a new app, Test…;
    - an app playing elsewhere;
    - "isn't running".

    The AI-off walk passes with the page in it.
- **[observed] A read-only `gm-sound list` on Kyle's desktop:** HDMI with
  the monitor's name, a Bluetooth headset with Music and Calls modes, two
  microphones told apart, the apps and the cards.
- **[observed] The build VM.**
  - **Setup:** `VMSOUND=1` (an emulated Intel HDA card), an installed-style
    config built from this tree, and VM-only autologin (WirePlumber takes a
    sound card only for the seat's active session) and `pactl`, removed
    afterwards (`deploy-normal.log`).
  1. **Step 0** (`step0-vm.log`): see SD1.
  2. **The list** (`vm-1-list.log`): the card's Line Out and Line In, two
     virtual outputs, and the card's modes.
  3. **Defaults, volume, mute, balance** (`vm-2-defaults-volume.log`):
     - each default shown by `wpctl status`;
     - volume and mute by `wpctl get-volume`;
     - balance by `pactl` after the fix (left 65 %, right 32 %, back to
       even);
     - a `wpctl` change seen by `gm-sound`.
  4. **An app** (`vm-4-apps.log`):
     - its volume (70 %);
     - moved to a virtual output, where it played;
     - after the serial fix, played again on the output it was sent to;
       back to the default, forgotten.
  5. **A card's mode** (`vm-5-mode.log`): "Speakers and headphones" (the
     input went away), then back with the microphone.
  6. **After a restart and a fresh login** (`vm-6-relogin.log`): the
     default output, 55 %, the balance and the mode were all kept
     (WirePlumber).
  7. **In the real session** (`vm-7-session.log`, `screens/`): the page
     and Noctalia's bar both showed 55 %, then both 30 % after `wpctl` set
     it from outside. The muted input showed its crossed-out, pressed
     button.
- **Not checked:**
  - **Test… and the level meter with real sound.** The VM's card plays
    into nothing and records silence; the meter stayed at zero, as it
    should. The UI tests cover Test…'s buttons.
  - **Headphones plugged in, HDMI sound, Bluetooth modes:** laptop checks.
  - **Clicking in the VM session:** no input injection. The UI tests cover
    the page, and the VM used the same commands through `gm-sound`.
  - **The keyring prompt** in the screenshots comes from the VM-only
    autologin.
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
