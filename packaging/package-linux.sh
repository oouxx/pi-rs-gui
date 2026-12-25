#!/usr/bin/env bash
set -euo pipefail

ARCH="$1"
TARGET="$2"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
APP_NAME="pi-rs-gui"
STAGE="dist/${APP_NAME}-${VERSION}-${ARCH}"

rm -rf dist
mkdir -p "${STAGE}/share/applications" "${STAGE}/share/icons/hicolor/256x256/apps"
cp "target/${TARGET}/release/${APP_NAME}" "${STAGE}/${APP_NAME}"
chmod 755 "${STAGE}/${APP_NAME}"
cp icons/128x128.png "${STAGE}/share/icons/hicolor/256x256/apps/pi-rs-gui.png"

cat > "${STAGE}/share/applications/pi-rs-gui.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=pi-rs-gui
Exec=pi-rs-gui
Icon=pi-rs-gui
Terminal=false
Categories=Development;
DESKTOP

cat > "${STAGE}/README.txt" <<README
Extract this archive and run ./pi-rs-gui-${VERSION}-${ARCH}/pi-rs-gui.
Copy share/applications and share/icons into ~/.local/share to add a desktop entry.
README

tar -czf "dist/${APP_NAME}_${VERSION}_${ARCH}.tar.gz" -C dist "${APP_NAME}-${VERSION}-${ARCH}"
ls -lh "dist/${APP_NAME}_${VERSION}_${ARCH}.tar.gz"
