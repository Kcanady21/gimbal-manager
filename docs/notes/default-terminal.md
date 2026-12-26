# "Open a terminal" is the default terminal (Dec 25)

Kyle: "release the current version" of Gimbal Terminal, "add it to the app
launcher, and set it as the default terminal for now so I can test it. Ghostty
stays until I'm comfortable with the new terminal."

gimbal-nix does that (`desktop/terminal.nix`): Alt+T starts
`gimbal-session app -- xdg-terminal-exec`, which opens the first terminal of
`xdg-terminals.list` that is installed. Settings → Keyboard → Keyboard shortcuts
(and Super+/) knows Gimbal's own shortcuts by their command, so this one needed
its name:

- **Open a terminal** is that command now, whichever terminal is the default.
- **Open Ghostty** is `ghostty`, which was "Open a terminal" before. It has no key by
  default, so both can have one while Kyle compares them. Whoever had given it a key
  of their own keeps that key, and Alt+T opens the default terminal
  (`a_key_of_ones_own_for_ghostty_outlives_the_new_terminal`).

An older Manager with the new shortcuts would say "Run “gimbal-session app --
xdg-terminal-exec”" for Alt+T, and "Open a terminal" would have no key.
**Release both together.**

Left alone:

- **Hold a key for accents** is off in terminals (`accents::TERMINALS`). Gimbal
  Terminal isn't on that list on purpose: its command box is an editor, where accents
  help, and while a program runs the app tells the desktop that it's a terminal
  (`Purpose::Terminal`), which turns them off.
- `rooms::RUNS_COMMANDS` and `restore::BUNDLED_FLATPAKS` name Ghostty as an
  imported app and as a Flatpak. Gimbal Terminal is neither.
