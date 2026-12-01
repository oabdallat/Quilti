#!/bin/sh
# Removes what install.sh installed (run with sudo). Your config in
# ~/.config/quilti is left alone.
set -eu
PREFIX=/usr/local
DATADIR=/usr/share
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; shift ;;
        --datadir) DATADIR="$2"; shift ;;
        *) echo "unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
rm -f "$PREFIX/bin/quilti" "$PREFIX/bin/quilti-session" \
    "$DATADIR/wayland-sessions/quilti.desktop" \
    "$DATADIR/xdg-desktop-portal/quilti-portals.conf"
echo "Quilti removed from the session list."
