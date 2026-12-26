# A key that comes up while the keyboard changes hands (Dec 25)

Found in a virtual Gimbal OS while Gimbal Terminal became the default terminal:
after Ctrl+Shift+T the new tab's box said "tttttttt…", until the next key.

**Why.** `gimbal-accents` holds the keyboard for one text field at a time. When the
focus goes to another field of the same window, it lets go and takes the keyboard again.
Mango can have sent it a key by then that it never reads: with the old grab, what is
still on its way is dropped. If that is the release of a key it had passed on as pressed,
nobody tells the app, and GTK repeats that key until another one is pressed. The gap is
as long as the way from Mango to the service: about a millisecond on a fast computer, ten
and more in the virtual machine.

It can happen with every shortcut that leads to another text field in the same window: a
new tab in Gimbal Terminal, Gimbal Text or a browser. The worst one would be Enter in a
terminal, which starts a program and goes to it.

**What it does now.** `accents::Machine` remembers which keys it passed on as pressed, and
letting go of the field (`reset`) releases them. If the real release comes afterwards, the
app hears of it twice, which does nothing. Ctrl, Shift, Alt and Super are left out: nothing
repeats them, and they may well be held for the next shortcut.

Test: `what_is_still_down_comes_up_when_the_field_goes`.
