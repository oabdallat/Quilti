# Quilti

A Wayland compositor written in Rust on [Smithay](https://github.com/Smithay/smithay), aiming
for tiling that works and feels like Pop!_OS / COSMIC auto-tiling, with KDE apps feeling at home.

MIT licensed. Quilti's code is written from scratch; Smithay and its `anvil`/`smallvil`
examples (MIT) are the only code it builds on.

## Status

| Phase | What | State |
|---|---|---|
| 1 | Skeleton: nested (winit) + headless backends, xdg-shell, keyboard/pointer, IPC | done |
| 2 | Tiling core (split tree, focus, move, orientation, float, close) | planned |
| 3 | Workspaces, stacks, mouse drag/resize, gaps, active hint, float rules, config | planned |
| 4 | Real session (DRM/KMS, libinput, libseat), `quilti.desktop` | planned |
| 5 | Daily driver: multi-monitor, XWayland, layer-shell, lock, screencast, clipboard, HiDPI | planned |

Design: [`docs/superpowers/specs/2026-12-01-quilti-design.md`](docs/superpowers/specs/2026-12-01-quilti-design.md)

## Building (Fedora)

```sh
sudo dnf install rust cargo wayland-devel libxkbcommon-devel pixman-devel mesa-libEGL-devel \
  mesa-libgbm-devel libinput-devel libseat-devel systemd-devel libdrm-devel libdisplay-info-devel foot
cargo build --release
```

## Running nested (inside your current desktop)

```sh
cargo run -p quilti -- -c foot        # opens a Quilti window with a terminal in it
```

| Key | Action |
|---|---|
| Super+T | terminal (foot, konsole or alacritty) |
| Super+Alt+Escape | quit Quilti |

When nested, your host desktop may grab Super-key combinations first.

## IPC

Quilti listens on `$XDG_RUNTIME_DIR/quilti-$WAYLAND_DISPLAY.sock` (mode 0600). One JSON request
per line:

```sh
quilti msg '{"cmd":"get_windows"}'
quilti msg '{"cmd":"screenshot","path":"/tmp/quilti.png"}'
quilti msg '{"cmd":"quit"}'
```

## Tests

```sh
cargo test --workspace --features quilti/test-hooks
```

Integration tests run a headless Quilti (Pixman CPU renderer, no GPU needed) and drive it with
`quilti-testclient` over IPC.
