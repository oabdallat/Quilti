#!/bin/sh
# Installs Quilti as a login session (run with sudo, from the repository root,
# after `cargo build --release`). It never changes your default session:
# Plasma Login Manager keeps remembering the last session you picked.
#
#   sudo ./resources/install.sh            # install
#   ./resources/install.sh --dry-run       # show what would be installed
set -eu

DRY=0
PREFIX=/usr/local
DATADIR=/usr/share
while [ $# -gt 0 ]; do
    case "$1" in
        --dry-run) DRY=1 ;;
        --prefix) PREFIX="$2"; shift ;;
        --datadir) DATADIR="$2"; shift ;;
        *) echo "unknown option $1" >&2; exit 2 ;;
    esac
    shift
done

BIN=target/release/quilti
if [ "$DRY" -eq 0 ] && [ ! -x "$BIN" ]; then
    echo "build first: cargo build --release" >&2
    exit 1
fi

run() {
    if [ "$DRY" -eq 1 ]; then
        echo "would run: $*"
    else
        "$@"
    fi
}

run install -Dm755 "$BIN" "$PREFIX/bin/quilti"
run install -Dm755 resources/quilti-session "$PREFIX/bin/quilti-session"
run install -Dm644 resources/quilti-portals.conf "$DATADIR/xdg-desktop-portal/quilti-portals.conf"

DESKTOP="$DATADIR/wayland-sessions/quilti.desktop"
if [ "$DRY" -eq 1 ]; then
    echo "would write: $DESKTOP (Exec=$PREFIX/bin/quilti-session)"
else
    install -d "$DATADIR/wayland-sessions"
    sed "s|/usr/local|$PREFIX|g" resources/quilti.desktop > "$DESKTOP"
    chmod 644 "$DESKTOP"
fi

echo "Done. Pick \"Quilti\" in the login screen's session menu, or run quilti-session from a TTY."
