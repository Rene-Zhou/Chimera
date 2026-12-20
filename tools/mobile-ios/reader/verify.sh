#!/bin/bash
set -euo pipefail
out=${1:-$(mktemp -d)}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")"/../../..
if [[ ${CHIMERA_REUSE_BRIDGE:-0} == 1 ]]; then
    test -s app/bridge/dist/_chimera/bridge.js
else
    pnpm --filter @chimera/bridge build
fi
scheme=ReaderProbe
lib=""
if [[ ${2:-} == --chm || ${2:-} == --port ]]; then
    export IPHONEOS_DEPLOYMENT_TARGET=17.0
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$out/cargo}"
    if [[ $2 == --port ]]; then
        scheme=PortProbe
        # Swift 固定符号由最终应用提供，这里只需静态库。
        cargo rustc -j2 -p chimera-app --lib --crate-type staticlib --target aarch64-apple-ios-sim \
            --features mobile-reader-runtime,mobile-reader-test-host -- --cfg chimera_ios_port_probe
    else
        scheme=CHMProbe
        cargo build -j2 -p chimera-app --lib --features mobile-reader-test-host --target aarch64-apple-ios-sim
    fi
    lib="$CARGO_TARGET_DIR/aarch64-apple-ios-sim/debug/libchimera_app_lib.a"
    test -s "$lib"
fi
cd tools/mobile-ios/reader
swiftc -swift-version 6 -warnings-as-errors Adapter/Wire.swift Tests/WireTests.swift -o "$out/wire-tests"
"$out/wire-tests"
xcodegen generate --project "$out"
xcodebuild -quiet -jobs 2 -project "$out/ReaderProbe.xcodeproj" -scheme "$scheme" \
    -configuration Debug -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath "$out/build" CODE_SIGNING_ALLOWED=NO PROBE_DIR="$PWD" PROBE_LIB="$lib" ANCHOR_IMAGE="$PWD/../../../fixtures/chm-src/anchors/tall.png" build
app="$out/build/Build/Products/Debug-iphonesimulator/$scheme.app"
python3 - "$app" <<'PY'
import pathlib
import plistlib
import sys

app = pathlib.Path(sys.argv[1])
info = plistlib.loads((app / 'Info.plist').read_bytes())
if info.get('CFBundleIdentifier') != 'io.github.rene.chimera.debug.' + app.stem.lower():
    sys.exit('调试标识错误')
if {'CFBundleDocumentTypes', 'UTImportedTypeDeclarations', 'UTExportedTypeDeclarations',
    'CFBundleURLTypes', 'NSAppTransportSecurity'} & info.keys():
    sys.exit('不得注册文档、网址或修改传输策略')
root = pathlib.Path('../../..')
www = root / 'app/mobile-reader/www'
anchors = root / 'fixtures/chm-src/anchors'
files = [www / 'index.ios.html', www / 'reader.css', www / 'reader.js']
loose = [root / 'app/bridge/dist/_chimera/bridge.js', anchors / 'index.htm',
         anchors / 'chapter.htm', anchors / 'tall.png']
if app.stem in ('CHMProbe', 'PortProbe'):
    if any((app / path.name).exists() for path in loose):
        sys.exit('CHM 模式不得携带散装正文资源')
    files.append(root / 'fixtures/chm-built/chmcmd/anchors.chm')
    if app.stem == 'CHMProbe':
        files.append(root / 'tools/mobile-reader-host/fixtures/reader-css/reader-css.chm')
    elif list(app.rglob('*.chm')) != [app / 'ReaderFixtures/anchors.chm']:
        sys.exit('端口验收应用只能携带 anchors.chm')
else:
    files.extend(loose)
for path in files:
    directory = app / 'ReaderFixtures' if path.suffix == '.chm' else app
    if not path.stat().st_size or path.read_bytes() != (directory / path.name).read_bytes():
        sys.exit(f'资源不一致: {path.name}')
print(f"Debug bundle OK: {info['CFBundleIdentifier']}, {len(files)} resources identical")
PY
echo "$app"
