# M5: Settings → Bluetooth

Built by Claude, Dec 6, 2026. Kyle: "Build as written". The brief is
`../gimbal-manager-prompts/M5-bluetooth.md`. It's the second page under D17:
a full page that acts on BlueZ and never on Noctalia's settings. Logs and
screenshots are in `../gimbal-nix-prompts/m5-logs/`.

Version: Gimbal Manager 0.15.0, released Dec 6 (tag `v0.15.0` at `c2fde5a`;
gimbal-nix `7373484` for `laptop.nix`'s comment (BT9) and `d07cda2` for the
bump; `deploy-release.log`, `publish-cache-d07cda2.log`). Kyle: "Release 0.15.0".

## What was built

### gm-core: `bluetooth.rs`

- **The model:**
  - adapters (path, address, name, powered, discoverable);
  - devices (address, own name, the name shown, icon, class, paired,
    connected, trusted, blocked, battery, services, signal);
  - the radio switch (soft and hard blocks).
- **Order:**
  - My devices: connected first, then by name;
  - nearby devices: strongest signal first. Devices without a name are
    hidden unless asked for.
- **Words:**
  - the type, from BlueZ's icon, then the Class of Device ("Headphones",
    "Mouse", "Phone", "Bluetooth device");
  - what a device does, from its services ("Music", "Calls", "Keyboard,
    mouse or controller", "File transfer", …);
  - a row's state ("Connected · Battery 80 %", "Not connected",
    "Blocked");
  - BlueZ's errors ("Pairing was turned down.", "The device didn't answer
    in time.").
- **The pairing questions:** each agent method as a heading and a question
  ("Does Pixel 9 show 123456?", "Type 123456 on K380, then press Enter.").
  PIN and passkey checks.
- **Audio devices,** for "Sound settings…".

### gm-system: `bluetooth.rs`

- **BlueZ over D-Bus through GIO** (BT2), as the user. BlueZ's policy lets
  any user call it (`bluetooth.conf`, `step0-vm.log`).
  - `GetManagedObjects`, read again on any BlueZ signal (properties,
    objects added or removed) and when BlueZ starts or stops. A burst of
    signals means one read.
  - The radio switch from `/sys/class/rfkill`.
- **The setters:** power (a soft radio block is cleared first with
  `rfkill unblock bluetooth`), the computer's name, discoverable (3
  minutes), scanning, pair (then trust and connect), cancel pairing,
  connect, disconnect, trust, block, rename (an empty name goes back to
  the device's own), forget.
- **The agent (BT3):** an `org.bluez.Agent1` object on the app's own bus
  connection, KeyboardDisplay, registered only while the guard
  (`Bluetooth::agent`) lives. It asks to be BlueZ's default only when told
  (the "find this one" dialog).
  - Only BlueZ's own bus name may call it; anyone else is refused.
  - A question dropped without an answer is turned down, so BlueZ never
    waits.
  - It reads the device's name and icon from BlueZ before passing a
    question on, so a phone that isn't listed yet is named.
- **`Bluetooth::fake()`** for the UI tests. It records calls, changes the
  state as BlueZ would, and asks the agent what a pairing would ask.
- **`examples/gm-bluetooth`:** list, power, name, scan, pair, connect,
  disconnect, trust, block, rename, forget, find. Questions are answered
  from `GM_BT_ANSWER` or the terminal. It's also a flake package, for the
  VM.

### gm-ui: `bluetooth_page.rs`

- **Settings → Bluetooth**, after Sound, and `--bluetooth`.
- **Top:**
  - Bluetooth on/off, with the radio switch in words: "Turned off by
    airplane mode or a key. Turning it on clears that."; a hardware switch
    can't be overridden;
  - This computer's name;
  - Adapter, only when there's more than one.
- **My devices:** icon, name, state and battery, and a Connect or
  Disconnect button. A row opens the device's page.
- **A device's page (BT6):**
  - its name, and "Use the device's own name";
  - type and battery;
  - Connected, Connect automatically, Block;
  - Sound settings… for audio devices (opens Settings → Sound);
  - Details: address, what it does;
  - Forget this device, after a question.
- **Add a device… (BT5):**
  - scans while open, and lists nearby devices ("Show devices without
    names");
  - pairs the chosen one with Gimbal Manager's own agent, not the default;
  - the questions appear over the dialog;
  - a refusal or failure says why and keeps the list.
- **Let a phone or computer find this one… (BT3):** discoverable with a
  3-minute countdown, Gimbal Manager as the default agent while it's open.
  Closing it ends both.
- **Connects only while shown,** like Sound. "Bluetooth isn't running on
  this computer." and "This computer has no Bluetooth." when that's so.

## Different from the brief, or found while building

- **Step 0 in the VM:**
  - the VM's kernel has `hci_vhci`;
  - `btvirt` built from the same BlueZ 5.87 source, VM-only, in
    `/root/btvirt` (kept there for later tests);
  - with two virtual controllers, BlueZ 5.87 gives the default agent back
    to the previous one when the current one leaves (`step0-vm-agent.log`).
- **After pairing, a failed connect isn't a failed pairing.** A device
  that offers nothing to connect to (seen with the virtual controllers)
  is paired; the dialog says "… is paired. Paired, but it didn't connect:
  …".
- **A bad device path is refused at once.** gio asserts on an invalid
  object path and the call never answers (seen in the VM: `pair` hung).
  Every call now checks the path first.
- **"Timeout was reached"** from gio reads as "The device didn't answer in
  time."
- **A device pairing with this computer may not be listed yet** when
  BlueZ asks, so the agent reads its name from BlueZ first (seen in the
  VM: the question showed the object path).
- **Scanning stops while pairing** (it slows pairing down) and starts
  again after a failure.
- **Clicking in the VM session still isn't possible.** `ydotool`'s
  virtual mouse didn't reach Mango. The dialogs are covered by the UI
  tests; the real BlueZ calls by `gm-bluetooth`, which uses the same
  library.

## Checks

- **[observed] `scripts/check.sh` passes** (`m5-logs/check.log`).
  - **gm-core: 164**, 7 new: order and nearby, types from icon and class,
    services and audio, states and names, questions, errors, typed codes.
  - **gm-system: 40**, 5 new: the stand-in's calls, power clearing a soft
    block, pairing asks the agent and its answer decides, an incoming
    question reaches the default agent only while it lives, a question
    for a device not listed yet.
  - **UI: 106**, 7 new:
    - the list, connect, battery, live changes, the name, off;
    - the radio switch;
    - a device's page: rename, reset, trust, block, forget with its
      question, Sound settings…;
    - Add a device: own agent, scanning, unnamed devices, turned down,
      paired, the dialog closing;
    - a PIN typed (cleared after reading), a shown code closing when
      pairing ends;
    - find this one: the default agent only while open, a question, a
      cancelled question;
    - "isn't running" and "no Bluetooth".

    The AI-off walk passes with the page in it.
- **[observed] The build VM, two virtual controllers** (`btvirt -l2`).
  The second one plays "the other device", with a `bluetoothctl` stand-in
  for its side.
  1. **`gm-bluetooth` against BlueZ** (`vm-1-client.log`):
     - lists both adapters as the user;
     - scans and finds the other controller;
     - pairs with its own agent ("Does gimbal-vm show 000000?" answered
       yes): Paired, Bonded, Trusted;
     - disconnect, trust off/on, rename and reset, block/unblock, the
       adapter's name, power off/on: each shown by `bluetoothctl`;
     - a change made with `bluetoothctl` shown by `gm-bluetooth`;
     - forget; a bad address refused.
  2. **The agent, both directions** (`vm-2-find.log`): with a stand-in as
     the default agent,
     - `find` (default agent while it runs): the phone's pairing was
       answered by Gimbal Manager, and the stand-in wasn't asked;
     - after `find` ended, not discoverable, and the next pairing went to
       the stand-in.
  3. **The real session with Noctalia** (`vm-3-session.log`,
     `vm-4-noctalia-agent.log`, `screens/`):
     - the page: on, the name, the Adapter choice, My devices, both
       buttons (`m5-2.png`);
     - a rename and a block made outside (busctl) shown on the page at
       once, Connect dimmed (`m5-5.png`);
     - **with Noctalia's own agent registered** (BlueZ started before the
       session): `find` answered the phone, named; after it ended, the
       next pairing request appeared in **Noctalia's** Bluetooth panel
       ("Pair gimbal-vm … Accept / Reject", `m5-7.png`);
     - a rename made with Gimbal Manager's code shown in Noctalia's panel
       at once (`m5-8.png`).
  - Afterwards the VM is back on gimbal-nix `5e699d6`, with the test bonds
    removed (`deploy-normal.log`).
- **Not checked:**
  - **Clicking through the page's dialogs in the VM** (no input there):
    the UI tests cover them.
  - **Real devices:** audio, battery levels, a keyboard's typed code, a
    phone. Laptop checks.
  - **The keyring prompt** in the screenshots comes from the VM-only
    autologin; it was closed, not answered.

## Real hardware (Kyle, on the laptop)

1. **The Soundcore Flare 2:** connect and disconnect from the page; its
   battery if it reports one; Sound settings….
2. **Pair a new device** from Add a device… (headphones, a mouse, or a
   keyboard that shows a code to type).
3. **Pair a phone from the phone** with "Let a phone or computer find
   this one…" open. Then close it and pair something from the phone
   again: Noctalia's panel should ask.
4. **Rename the laptop's Bluetooth name;** the phone sees the new name.
5. **Noctalia in step:** connect, rename or forget in one, see it in the
   other.
