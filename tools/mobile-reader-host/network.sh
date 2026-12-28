#!/usr/bin/env bash
# 从仓库根目录执行。T3 设备面板负责启动，脚本只构建、检查包或等候新报告。
set -euo pipefail

app=io.github.rene.chimera.debug
case "${1:-}" in
  build-android)
    (cd app && WRY_ANDROID_LIBRARY=chimera_app_lib pnpm dlx @tauri-apps/cli@2.13.0 \
      android build --debug --target aarch64 --apk --features reader-network-smoke)
    bash tools/mobile-android/reader/check-apk.sh network
    exit 0
    ;;
  build-ios)
    tools/mobile-ios/prepare.sh
    (cd app/src-tauri && pnpm dlx @tauri-apps/cli@2.13.0 ios build --ci --debug --no-sign \
      --archive-only --target aarch64-sim --features reader-network-smoke)
    exit 0
    ;;
  android)
    [[ ${2:?指定模拟器序号} == emulator-* ]]
    serial=$2
    report_time() { adb -s "$serial" shell run-as "$app" stat -c %Y cache/reader-network.txt; }
    read_report() { adb -s "$serial" shell run-as "$app" cat cache/reader-network.txt; }
    ;;
  ios)
    data=$(xcrun simctl get_app_container "${2:?指定模拟器 UDID}" "$app" data)
    file="$data/Library/Caches/$app/reader-network.txt"
    report_time() { stat -f %m "$file"; }
    read_report() { cat "$file"; }
    ;;
  *)
    echo '用法：network.sh build-android|build-ios 或 network.sh android|ios 模拟器标识' >&2
    exit 2 ;;
esac

# 更新安装可能保留缓存。先记录旧报告，只接受此后写入的完整结果。
previous=$(report_time 2>/dev/null || true)
echo "请在设备面板启动本次验收包，等候新报告"
for ((i=0; i<60; i++)); do
  sleep 1
  current=$(report_time 2>/dev/null || true)
  if [[ $current =~ ^[0-9]+$ && $current != "$previous" ]]; then
    read_report | python3 tools/mobile-reader-host/check-network.py "$1"
    exit 0
  fi
done
echo '60 秒内没有新的回环报告' >&2
exit 1
