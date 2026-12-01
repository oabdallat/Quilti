# Trying Quilti as a real session

These checks need you at the machine: Quilti has to own the screen, which
it can't do inside your running KDE session. Nothing here changes your
default session. If anything goes wrong, Ctrl+Alt+F1 (or F2) brings you
back to the login screen / KDE, and `sudo ./resources/uninstall.sh` removes
Quilti from the session list.

## 0. Once: build and install

```sh
sudo dnf install libinput-devel libseat-devel systemd-devel mesa-libgbm-devel libdrm-devel \
  pixman-devel libdisplay-info-devel foot xdg-desktop-portal-wlr
cargo build --release
sudo ./resources/install.sh        # or first: ./resources/install.sh --dry-run
```

## 1. From a text console (TTY3) — do this first

1. Press **Ctrl+Alt+F3**, log in with your user.
2. Run `quilti-session` (or `/usr/local/bin/quilti-session`).
3. Expect: the screen switches to Quilti's dark background with a mouse pointer.
   - [ ] the pointer moves with the mouse / touchpad
   - [ ] **Super+T** opens a terminal (foot or Konsole); typing works
   - [ ] open 3 terminals: they tile like Pop (left | right split top/bottom)
   - [ ] Super+arrows move focus, Super+Shift+arrows move windows, Super+Y toggles tiling
   - [ ] drag a title bar onto another window: a blue preview, then it swaps
   - [ ] **Ctrl+Alt+F1** goes back to KDE; **Ctrl+Alt+F3** returns to Quilti and it still works
   - [ ] After coming back from F1, type in the terminal: no key acts as if Ctrl or Alt were still held
   - [ ] **Super+Alt+Escape** quits back to the TTY prompt
4. If it fails to start, the reason is printed in the terminal and in
   `journalctl --user -t quilti -b`.

## 2. From the login screen

1. Log out of KDE. In Plasma Login Manager open the session menu and pick **Quilti**.
2. Log in.
   - [ ] the same checks as above work
   - [ ] `quilti msg '{"cmd":"get_tree"}'` in a Quilti terminal prints the layout
   - [ ] KDE apps (Dolphin, Kate) open with Breeze and Quilti's title bars
3. Quit with Super+Alt+Escape: you are back at the login screen.
   - [ ] the session menu still defaults to whatever you pick next time (KDE stays your choice)

Please send me the output of `journalctl --user -t quilti -b --no-pager | tail -50`
for any check that fails.
