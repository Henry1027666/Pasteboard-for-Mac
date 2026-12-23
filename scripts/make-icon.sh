#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
WORK="$(mktemp -d /tmp/pasteboard-icon.XXXXXX)"
trap 'rm -rf "$WORK"' EXIT
ICONSET="$WORK/AppIcon.iconset"
mkdir -p "$ICONSET"
swift scripts/make-icon.swift "$WORK/icon-1024.png" >/dev/null

for spec in "16 16" "32 32" "128 128" "256 256" "512 512"; do
    name="icon_${spec%% *}x${spec##* }"
    sips -z "${spec##* }" "${spec##* }" "$WORK/icon-1024.png" --out "$ICONSET/$name.png" >/dev/null
    doubled=$(( ${spec##* } * 2 ))
    sips -z "$doubled" "$doubled" "$WORK/icon-1024.png" --out "$ICONSET/$name@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o Resources/AppIcon.icns
