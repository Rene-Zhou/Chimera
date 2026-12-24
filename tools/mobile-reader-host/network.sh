#!/usr/bin/env bash
# 从仓库根目录执行。T3 设备面板负责启动，脚本只构建、检查包或读取已运行的报告。
set -euo pipefail

app=io.github.rene.chimera.debug
case "${1:-}" in
  build-android)
    (cd app && WRY_ANDROID_LIBRARY=chimera_app_lib pnpm dlx @tauri-apps/cli@2.13.0 \
      android build --debug --target aarch64 --apk --features reader-network-smoke)
    bash tools/mobile-android/reader/check-apk.sh network
    ;;
  build-ios)
    tools/mobile-ios/prepare.sh
    (cd app/src-tauri && pnpm dlx @tauri-apps/cli@2.13.0 ios build --ci --debug --no-sign \
      --archive-only --target aarch64-sim --features reader-network-smoke)
    ;;
  android)
    [[ ${2:?指定模拟器序号} == emulator-* ]]
    adb -s "$2" shell run-as "$app" cat cache/reader-network.txt | \
      python3 tools/mobile-reader-host/check-network.py android
    ;;
  ios)
    data=$(xcrun simctl get_app_container "${2:?指定模拟器 UDID}" "$app" data)
    python3 tools/mobile-reader-host/check-network.py ios < "$data/Library/Caches/$app/reader-network.txt"
    ;;
  *)
    echo '用法：network.sh build-android|build-ios 或 network.sh android|ios 模拟器标识' >&2
    exit 2 ;;
esac
