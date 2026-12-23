#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."

PROFILE="${1:-release}"
APP="target/Pasteboard.app"

if [[ "$PROFILE" == "release" ]]; then
    cargo build --release
elif [[ "$PROFILE" == "debug" ]]; then
    cargo build
else
    echo "用法：$0 [release|debug]" >&2
    exit 2
fi

mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/$PROFILE/pasteboard" "$APP/Contents/MacOS/Pasteboard"
cp Resources/Info.plist "$APP/Contents/Info.plist"
if [[ -f Resources/AppIcon.icns ]]; then
    cp Resources/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
fi
codesign --force --sign - --timestamp=none "$APP" >/dev/null

echo "$APP"
