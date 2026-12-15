#!/bin/bash
set -euo pipefail
out=${1:-$(mktemp -d)}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")"/../../..
pnpm --filter @chimera/bridge build
cd tools/mobile-ios/reader
swiftc -swift-version 6 -warnings-as-errors Adapter/Wire.swift Tests/WireTests.swift -o "$out/wire-tests"
"$out/wire-tests"
xcodegen generate --project "$out"
xcodebuild -quiet -project "$out/ReaderProbe.xcodeproj" -scheme ReaderProbe \
    -configuration Debug -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath "$out/build" CODE_SIGNING_ALLOWED=NO ANCHOR_IMAGE="$PWD/../../../fixtures/chm-src/anchors/tall.png" build
app="$out/build/Build/Products/Debug-iphonesimulator/ReaderProbe.app"
python3 - "$app" <<'PY'
import pathlib
import plistlib
import sys

app = pathlib.Path(sys.argv[1])
info = plistlib.loads((app / 'Info.plist').read_bytes())
if info.get('CFBundleIdentifier') != 'io.github.rene.chimera.debug.readerprobe':
    sys.exit('调试标识错误')
if {'CFBundleDocumentTypes', 'UTImportedTypeDeclarations', 'UTExportedTypeDeclarations',
    'CFBundleURLTypes', 'NSAppTransportSecurity'} & info.keys():
    sys.exit('不得注册文档、网址或修改传输策略')
root = pathlib.Path('../../..')
www = root / 'app/mobile-reader/www'
anchors = root / 'fixtures/chm-src/anchors'
files = [www / 'index.ios.html', www / 'reader.css', www / 'reader.js',
         root / 'app/bridge/dist/_chimera/bridge.js', anchors / 'index.htm',
         anchors / 'chapter.htm', anchors / 'tall.png']
for path in files:
    if not path.stat().st_size or path.read_bytes() != (app / path.name).read_bytes():
        sys.exit(f'资源不一致: {path.name}')
print(f"Debug bundle OK: {info['CFBundleIdentifier']}, {len(files)} resources identical")
PY
echo "$app"
