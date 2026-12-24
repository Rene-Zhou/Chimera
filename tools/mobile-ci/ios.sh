#!/usr/bin/env bash
# GitHub Apple Silicon runner，仓库根目录。构建不启动模拟器。
set -euo pipefail

xcodebuild -version
xcrun --sdk iphonesimulator --show-sdk-version
xcrun --sdk iphoneos --show-sdk-version
out=$(mktemp -d "${RUNNER_TEMP:?}/chimera-ios.XXXXXX")
(
  cd "$out"
  curl --fail --location --retry 3 -o xcodegen.zip \
    https://github.com/yonaskolb/XcodeGen/releases/download/2.49.1/xcodegen.zip
  echo '85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b  xcodegen.zip' | shasum -a 256 -c -
  unzip -q xcodegen.zip
)
generator=$(find "$out" -type f -name xcodegen)
test -x "$generator"
export PATH="${generator%/*}:$PATH"
xcodegen --version
rustup target add aarch64-apple-ios-sim aarch64-apple-ios
tools/mobile-ios/prepare.sh
(
  cd app/src-tauri
  # 两个目标共用静态库路径和归档名，每次归档后立即移出。
  for target in aarch64-sim aarch64; do
    pnpm dlx @tauri-apps/cli@2.13.0 ios build --ci --debug --no-sign --archive-only --target "$target"
    test -s ../ui/dist/index.html
    test -s ../bridge/dist/_chimera/bridge.js
    archive="$out/$target.xcarchive"
    mv gen/apple/build/chimera-app_iOS.xcarchive "$archive"
    xcrun lipo "$archive/Products/Applications/Chimera.app/Chimera" -verify_arch arm64
  done
)
PYTHON_COLORS=0 python3 -B tools/mobile-ios/check.py "$out/aarch64-sim.xcarchive" "$out/aarch64.xcarchive" \
  2>&1 | tee "$out/check.log"
grep -E '^Ran [1-9][0-9]* tests? ' "$out/check.log"
for check in generated_script default_has_no_associations distribution_only unsigned_debug_archives; do
  grep -E "^test_${check} .*\.\.\. ok$" "$out/check.log"
done
bash tools/mobile-reader-host/network.sh build-ios
python3 tools/mobile-ci/check-ios-network.py ordinary "$out/aarch64-sim.xcarchive" "$out/aarch64.xcarchive"
python3 tools/mobile-ci/check-ios-network.py network app/src-tauri/gen/apple/build/chimera-app_iOS.xcarchive
