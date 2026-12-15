#!/bin/bash
# 在仓库根目录检查 Tauri 刚输出的 debug APK，不读取或修改设备。
set -euo pipefail
mode=${1:?reader or ordinary}
apk=app/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
base=io.github.rene.chimera.debug
id=$(apkanalyzer manifest application-id "$apk")
manifest=$(apkanalyzer manifest print "$apk")
classes=$(apkanalyzer dex packages --defined-only "$apk" | awk '$1 == "C" {print $NF}')
entries=$(unzip -Z1 "$apk")
echo "applicationId=$id"
grep -Fqx "$base.MainActivity" <<< "$classes"
grep -Fq 'android:usesCleartextTraffic="false"' <<< "$manifest"
if grep -Eq 'android.permission.INTERNET|android.intent.action.VIEW' <<< "$manifest"; then
    echo '发现网络权限或文件打开入口' >&2
    exit 1
fi

case "$mode" in
    reader)
        [[ $id == "$base.reader" ]]
        grep -Fq "android:name=\"$base.reader.ReaderSmoke\"" <<< "$manifest"
        for name in reader.ReaderSmoke reader.ReaderProbe reader.ReaderChannel reader.SampleResources composition.ReaderLayer; do
            grep -Fqx "$base.$name" <<< "$classes"
        done
        for name in index.android.html reader.js reader.css; do
            unzip -p "$apk" "assets/reader/$name" | cmp "app/mobile-reader/www/$name" -
        done
        unzip -p "$apk" assets/reader/bridge.js | cmp app/bridge/dist/_chimera/bridge.js -
        echo '验收入口、布局和资源检查通过，父页三份文件与构建的 bridge.js 逐字节相同'
        ;;
    ordinary)
        [[ $id == "$base" ]]
        if grep -Eq 'ReaderSmoke|Chimera Reader' <<< "$manifest" ||
           grep -Eq '\.debug\.(reader\.|composition\.ReaderLayer)' <<< "$classes" ||
           grep -Eq '^assets/reader/' <<< "$entries"; then
            echo '普通 APK 混入验收入口、类或资源' >&2
            exit 1
        fi
        echo '普通 APK 检查通过，清单无验收入口，DEX 无阅读验收类和布局原型，assets 无验收资源'
        ;;
    *) exit 2 ;;
esac
