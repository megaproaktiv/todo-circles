#!/bin/bash
# Builds Circle-ToDo.app (optimised) into dist/ and copies it into the Programs folder.
# Usage: packaging/make-mac-app.sh [--no-install]
# Nothing is deleted: files are replaced one by one (safe while the app runs; restart it afterwards).
set -euo pipefail
cd "$(dirname "$0")/.."

APP_NAME="Circle-ToDo"
BIN="circle-todo"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
DIST="dist"
BUNDLE="$DIST/$APP_NAME.app"
ICONSET="$DIST/AppIcon.iconset"

cargo build --release

mkdir -p "$BUNDLE/Contents/MacOS" "$BUNDLE/Contents/Resources" "$ICONSET"
cp -f "target/release/$BIN" "$BUNDLE/Contents/MacOS/$BIN"

# Icon: render PNGs with the app itself, then pack them into an .icns file.
"target/release/$BIN" --write-icons "$ICONSET"
iconutil -c icns "$ICONSET" -o "$BUNDLE/Contents/Resources/AppIcon.icns"

cat > "$BUNDLE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$APP_NAME</string>
    <key>CFBundleDisplayName</key><string>$APP_NAME</string>
    <key>CFBundleIdentifier</key><string>app.circle-todo.desktop</string>
    <key>CFBundleExecutable</key><string>$BIN</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

# Local (ad-hoc) signature so macOS accepts the bundle on this Mac.
codesign --force --deep --sign - "$BUNDLE"
echo "Built $BUNDLE"

if [[ "${1:-}" != "--no-install" ]]; then
    TARGET="/Applications"
    if [[ ! -w "$TARGET" ]]; then
        TARGET="$HOME/Applications"
        mkdir -p "$TARGET"
    fi
    # Each file is copied next to its old version and then renamed over it, so a
    # running copy keeps working until it is restarted. Nothing is deleted.
    DEST="$TARGET/$APP_NAME.app"
    (cd "$BUNDLE" && find . -type f) | while IFS= read -r f; do
        mkdir -p "$DEST/$(dirname "$f")"
        cp -f "$BUNDLE/$f" "$DEST/$f.new"
        mv -f "$DEST/$f.new" "$DEST/$f"
    done
    # Re-seal in case the installed app holds extra files from an older version.
    codesign --verify "$DEST" 2>/dev/null || codesign --force --deep --sign - "$DEST"
    echo "Installed $DEST"
fi
