#!/usr/bin/env bash
# Build the Linux release: release binaries, desktop integration and an
# installer, packed as dist/isoforge-VERSION-linux-ARCH.tar.gz with a SHA-256 file.
# Used by .github/workflows/release.yml, and runnable locally.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
ARCH="$(uname -m)"
NAME="isoforge-${VERSION}-linux-${ARCH}"

cargo build --release -p isoforge-cli -p isoforge-gui

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
STAGE="$WORK/$NAME"
mkdir -p "$STAGE/bin" "$STAGE/share/applications" \
         "$STAGE/share/icons/hicolor/scalable/apps" "$STAGE/share/polkit-1/actions"

install -m755 target/release/isoforge target/release/isoforge-gui "$STAGE/bin/"
install -m644 data/io.github.foundryosss.IsoForge.desktop "$STAGE/share/applications/"
install -m644 data/icons/io.github.foundryosss.IsoForge.svg "$STAGE/share/icons/hicolor/scalable/apps/"
install -m644 data/io.github.foundryosss.isoforge.policy "$STAGE/share/polkit-1/actions/"
install -m755 packaging/install.sh "$STAGE/install.sh"
install -m644 README.md LICENSE "$STAGE/"

mkdir -p dist
tar -C "$WORK" -czf "dist/$NAME.tar.gz" "$NAME"
(cd dist && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256")

# Release notes shipped alongside the assets.
cat > "$WORK/NOTES.md" <<NOTES
IsoForge ${VERSION} for Linux (${ARCH}).

**Install**

\`\`\`sh
tar xf $NAME.tar.gz
cd $NAME
sudo ./install.sh
\`\`\`

**Requirements:** the GUI needs GTK 4.14+ and libadwaita 1.5+ (Ubuntu 24.04 or
newer, Debian 13 or newer, Fedora 40 or newer). The command-line tool needs
only a normal glibc system.

**Verify the download:** \`sha256sum -c $NAME.tar.gz.sha256\`
NOTES
cp "$WORK/NOTES.md" dist/NOTES.md
echo "Built dist/$NAME.tar.gz"
