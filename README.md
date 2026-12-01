# Quilti

A Wayland compositor written in Rust on [Smithay](https://github.com/Smithay/smithay), aiming
for tiling that works and feels like Pop!_OS / COSMIC auto-tiling, with KDE apps feeling at home.

MIT licensed. Quilti's code is written from scratch; Smithay and its `anvil`/`smallvil`
examples (MIT) are the only code it builds on.

## Status

| Phase | What | State |
|---|---|---|
| 1 | Skeleton: nested (winit) + headless backends, xdg-shell, keyboard/pointer, IPC | done |
| 2 | Tiling core (split tree, focus, move, orientation, float, close) | done |
| 3 | Workspaces, stacks, mouse drag/resize, gaps, active hint, float rules, config | done |
| 4 | Real session (DRM/KMS, libinput, libseat), `quilti.desktop` | built; awaiting hardware check ([checklist](docs/testing/real-session.md)) |
| 5 | Daily driver: multi-monitor, XWayland, layer-shell, lock, screencast, clipboard, HiDPI | built and tested headless/nested; hardware checks in the [checklist](docs/testing/real-session.md) |

Design: [`docs/superpowers/specs/2026-12-01-quilti-design.md`](docs/superpowers/specs/2026-12-01-quilti-design.md)

## Building (Fedora)

```sh
sudo dnf install rust cargo wayland-devel libxkbcommon-devel pixman-devel mesa-libEGL-devel \
  mesa-libgbm-devel libinput-devel libseat-devel systemd-devel libdrm-devel libdisplay-info-devel foot \
  xorg-x11-server-Xwayland xdg-desktop-portal-wlr
cargo build --release
```

## Running as your session

```sh
cargo build --release
sudo ./resources/install.sh      # adds "Quilti" to the login screen's session menu
```

Try it from a text console first (Ctrl+Alt+F3, log in, run `quilti-session`), then pick
**Quilti** in Plasma Login Manager. It never becomes the default session; Ctrl+Alt+F1…F12
switch consoles, Super+Alt+Escape quits. Logs: `journalctl --user -t quilti -b`.
Step-by-step checks: [docs/testing/real-session.md](docs/testing/real-session.md).
Remove with `sudo ./resources/uninstall.sh`.

## Running nested (inside your current desktop)

```sh
cargo run -p quilti -- -c foot        # opens a Quilti window with a terminal in it
```

Tiling follows Pop!_OS / COSMIC: a new window splits the focused tile (side by side if the tile is
wider than tall, otherwise top/bottom); closing a window gives its space back. Dialogs and
fixed-size windows float.

| Key (COSMIC defaults) | Action |
|---|---|
| Super+←↓↑→ or Super+H/J/K/L | focus window in that direction (inside a stack: switch tab first) |
| Super+Shift+←↓↑→ or Super+Shift+H/J/K/L | move window (swap, enter a split, join a stack, leave a stack) |
| Super+O | flip the focused split (side by side ↔ stacked) |
| Super+S | stack the focused window (tabs) / unstack |
| Super+G | float / tile the focused window |
| Super+Y | auto-tiling on/off for this workspace |
| Super+M | maximize |
| Super+F11 | fullscreen |
| Super+R, Super+Shift+R | resize mode (arrows grow / shrink), Enter or Escape leaves |
| Super+X | swap mode (arrows pick, Enter or Super+X swaps, Escape cancels) |
| Super+1…9 / Super+0 | switch workspace / previous workspace |
| Super+Shift+1…9 / Super+Shift+0 | move window to workspace |
| Super+Ctrl+←→ (H/L, ↑↓, K/J) | previous / next workspace (+Shift: move window) |
| Super+Q, Alt+F4 | close |
| Super+T | terminal |
| Super+Alt+Escape | quit Quilti |

Mouse: drag a title bar (or tab) onto another tile: the centre swaps, an edge splits that tile
(a translucent preview shows where it lands), a tab bar joins the stack. Drag the gap between
tiles to resize. Super+left drag moves, Super+right drag resizes floating windows. The × on a
title bar closes the window.

**Nested inside KDE (or any desktop), use Alt instead of Super**, because the host desktop grabs
Super shortcuts. Set `QUILTI_NESTED_MOD=super` to keep Super.

## What works with it

- **Bars, launchers, notifications, wallpapers** (wlr-layer-shell): waybar, fuzzel, mako, swaybg, …
  Bars' exclusive zones shrink the tiling area; fullscreen windows cover the top layer.
- **Screen locking** (ext-session-lock): swaylock, hyprlock. A crashed locker leaves the screen
  locked (dark red) until a new locker starts.
- **Screenshots and screen sharing** (ext-image-copy-capture): grim, and through
  xdg-desktop-portal-wlr for browsers, OBS and Spectacle's portal mode.
- **Clipboard** (data device, primary selection, wlr/ext data control): wl-copy/wl-paste,
  clipboard managers; X11 and Wayland apps share the clipboard.
- **X11 apps** (XWayland): tiled like Wayland apps; dialogs float. `QUILTI_NO_XWAYLAND=1` turns it off.
- **Several monitors**: each has its own nine workspaces; Super+arrows cross monitors at the edge;
  unplugging moves windows to the remaining monitor and plugging back returns them.
- **HiDPI**: per-monitor scale (fractional too), title bars and text drawn sharp.
- Also: xdg-activation, idle inhibit/notify, keyboard shortcut inhibit (VMs, remote desktops),
  pointer constraints and relative pointer (games), cursor-shape, viewporter, presentation time.

## Configuration

`~/.config/quilti/config.toml` (all optional; `quilti msg '{"cmd":"reload"}'` re-reads it):

```toml
autostart = ["waybar"]

[general]
terminal = "foot"
gaps = [0, 8]                 # outer, inner
active_hint = true
active_hint_color = "#4fc3f7"
title_bars = true             # draw title bars for apps that support server-side decorations

[keyboard]
layout = "us,ara"
options = "grp:alt_shift_toggle"
repeat_rate = 25
repeat_delay = 600

[float_rules]                 # regular expressions; these windows never tile
app_ids = ["^pavucontrol$"]
titles = ["^Picture-in-Picture$"]

[bindings]
"Super+B" = "spawn firefox"
"Super+Return" = "terminal"
"Super+T" = "none"            # remove a default

[[output]]                    # one per monitor, by connector name (see `get_tree` "outputs")
name = "DP-1"
mode = "2560x1440@144"        # else the monitor's preferred mode
scale = 1.5
position = [1920, 0]          # else placed right of the others

[[output]]
name = "eDP-1"
enabled = false
```

## IPC

Quilti listens on `$XDG_RUNTIME_DIR/quilti-$WAYLAND_DISPLAY.sock` (mode 0600). One JSON request
per line:

```sh
quilti msg '{"cmd":"get_windows"}'
quilti msg '{"cmd":"get_tree"}'                       # e.g. "layout": "Row[1,Col[2,3]]"
quilti msg '{"cmd":"action","action":"focus_left"}'   # any key-binding action by name
quilti msg '{"cmd":"screenshot","path":"/tmp/quilti.png"}'
quilti msg '{"cmd":"quit"}'
```

## Tests

```sh
cargo test --workspace --features quilti/test-hooks
```

Integration tests run a headless Quilti (Pixman CPU renderer, no GPU needed) and drive it with
`quilti-testclient` over IPC.
