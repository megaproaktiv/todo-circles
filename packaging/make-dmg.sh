#!/bin/bash
# Builds Circle-ToDo.app and packs it into dist/Circle-ToDo-<version>.dmg
# (app + shortcut to Applications, for drag-and-drop installing).
# Usage: packaging/make-dmg.sh [--install]
#   --install  also installs the app from the finished DMG into Applications.
set -euo pipefail
cd "$(dirname "$0")/.."

APP_NAME="Circle-ToDo"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
DIST="dist"
STAGE="$DIST/dmg-$VERSION"
DMG="$DIST/$APP_NAME-$VERSION.dmg"

packaging/make-mac-app.sh --no-install

# Fresh staging folder per version (nothing is deleted).
mkdir -p "$STAGE"
ditto "$DIST/$APP_NAME.app" "$STAGE/$APP_NAME.app"
[[ -L "$STAGE/Applications" ]] || ln -s /Applications "$STAGE/Applications"

hdiutil create -volname "$APP_NAME $VERSION" -srcfolder "$STAGE" -fs HFS+ \
    -format UDZO -imagekey zlib-level=9 -ov "$DMG" >/dev/null
hdiutil verify "$DMG" >/dev/null
echo "Built $DMG"

if [[ "${1:-}" == "--install" ]]; then
    MNT="$DIST/mnt-$VERSION"
    mkdir -p "$MNT"
    hdiutil attach "$DMG" -readonly -nobrowse -mountpoint "$MNT" >/dev/null
    SRC="$MNT/$APP_NAME.app"
    TARGET="/Applications"
    [[ -w "$TARGET" ]] || { TARGET="$HOME/Applications"; mkdir -p "$TARGET"; }
    DEST="$TARGET/$APP_NAME.app"
    # Replace file by file (rename over the old one): safe while the app runs.
    (cd "$SRC" && find . -type f) | while IFS= read -r f; do
        mkdir -p "$DEST/$(dirname "$f")"
        cp -f "$SRC/$f" "$DEST/$f.new"
        mv -f "$DEST/$f.new" "$DEST/$f"
    done
    hdiutil detach "$MNT" >/dev/null
    # Re-seal in case the installed app holds extra files from an older version.
    codesign --verify "$DEST" 2>/dev/null || codesign --force --deep --sign - "$DEST"
    echo "Installed $DEST from $DMG"
fi
