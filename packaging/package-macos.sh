#!/usr/bin/env bash
set -euo pipefail

ARCH="$1"
TARGET="$2"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
APP_NAME="pi-rs-gui"
BUNDLE="dist/${APP_NAME}.app"

rm -rf dist
mkdir -p "${BUNDLE}/Contents/MacOS" "${BUNDLE}/Contents/Resources"
cp "target/${TARGET}/release/${APP_NAME}" "${BUNDLE}/Contents/MacOS/${APP_NAME}"
cp icons/icon.icns "${BUNDLE}/Contents/Resources/icon.icns"

cat > "${BUNDLE}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>${APP_NAME}</string>
  <key>CFBundleDisplayName</key><string>${APP_NAME}</string>
  <key>CFBundleIdentifier</key><string>com.pi-rs-gui</string>
  <key>CFBundleExecutable</key><string>${APP_NAME}</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "${BUNDLE}/Contents/Info.plist"
codesign --force --deep --sign - "${BUNDLE}"
tar -czf "dist/${APP_NAME}_${VERSION}_${ARCH}.app.tar.gz" -C dist "${APP_NAME}.app"
ls -lh dist
