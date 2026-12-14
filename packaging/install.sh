#!/bin/sh
# Install or remove IsoForge from an extracted release tarball.
#
#   sudo ./install.sh              install into /usr
#   sudo ./install.sh --uninstall  remove it again
#
# PREFIX=/usr/local also works, but the polkit policy hard-codes
# /usr/bin/isoforge, so writing from the GUI needs the default /usr.
set -eu

PREFIX="${PREFIX:-/usr}"
APP_ID=io.github.foundryosss.IsoForge
HERE="$(cd "$(dirname "$0")" && pwd)"

if [ "$(id -u)" -ne 0 ]; then
    echo "error: run as root, e.g. sudo ./install.sh" >&2
    exit 1
fi

refresh_caches() {
    gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" 2>/dev/null || true
    update-desktop-database -q "$PREFIX/share/applications" 2>/dev/null || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$PREFIX/bin/isoforge" "$PREFIX/bin/isoforge-gui" \
          "$PREFIX/share/applications/$APP_ID.desktop" \
          "$PREFIX/share/icons/hicolor/scalable/apps/$APP_ID.svg" \
          "$PREFIX/share/polkit-1/actions/io.github.foundryosss.isoforge.policy"
    refresh_caches
    echo "IsoForge removed from $PREFIX"
    exit 0
fi

install -Dm755 "$HERE/bin/isoforge"     "$PREFIX/bin/isoforge"
install -Dm755 "$HERE/bin/isoforge-gui" "$PREFIX/bin/isoforge-gui"
install -Dm644 "$HERE/share/applications/$APP_ID.desktop" \
    "$PREFIX/share/applications/$APP_ID.desktop"
install -Dm644 "$HERE/share/icons/hicolor/scalable/apps/$APP_ID.svg" \
    "$PREFIX/share/icons/hicolor/scalable/apps/$APP_ID.svg"
install -Dm644 "$HERE/share/polkit-1/actions/io.github.foundryosss.isoforge.policy" \
    "$PREFIX/share/polkit-1/actions/io.github.foundryosss.isoforge.policy"
refresh_caches
echo "IsoForge installed to $PREFIX. Start it from your applications menu or run: isoforge-gui"
