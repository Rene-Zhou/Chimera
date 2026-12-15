#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
out=${1:-$(mktemp -d)}
mkdir -p "$out"
out=$(cd "$out" && pwd)
swiftc Layout/ReaderLayout.swift Tests/LayoutTests.swift -o "$out/layout-tests"
"$out/layout-tests"
xcodegen generate --project "$out"
xcodebuild -quiet -project "$out/CompositionProbe.xcodeproj" -scheme CompositionProbe \
    -configuration Debug -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath "$out/build" CODE_SIGNING_ALLOWED=NO build
app="$out/build/Build/Products/Debug-iphonesimulator/CompositionProbe.app"
python3 - "$app/Info.plist" <<'PY'
import plistlib
import sys

with open(sys.argv[1], "rb") as stream:
    info = plistlib.load(stream)
if info.get("CFBundleIdentifier") != "io.github.rene.chimera.debug.composition":
    sys.exit("调试标识错误")
if {"CFBundleDocumentTypes", "UTImportedTypeDeclarations", "UTExportedTypeDeclarations"} & info.keys():
    sys.exit("样例不得声明文档类型")
print("Debug bundle OK:", info["CFBundleIdentifier"])
PY
echo "$app"
