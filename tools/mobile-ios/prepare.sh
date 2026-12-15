#!/bin/sh
set -eu
cd "$(dirname "$0")/../../app/src-tauri/gen/apple"
mkdir -p assets Externals Assets.xcassets/AppIcon.appiconset
xcrun swift ../../../../tools/mobile-ios/icon.swift ../../../../assets/icon/chimera-preview.png \
    Assets.xcassets/AppIcon.appiconset/Chimera.png
cat > Assets.xcassets/AppIcon.appiconset/Contents.json <<'JSON'
{
  "images": [
    { "filename": "Chimera.png", "idiom": "universal", "platform": "ios", "size": "1024x1024" }
  ],
  "info": { "author": "xcode", "version": 1 }
}
JSON
sh ./generate.sh "$@"
